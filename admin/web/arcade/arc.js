// Die Arcade-Ebene der Nutzer-Seite (Plan v1-apps-ledger Schritt 6, Nutzer 2026-12-23): wer beim Anmelden "Arcade" waehlt,
// hat seinen @name auf der ARCADE-Chain (tARC), das Wallet beginnt dort, und der Messenger ist der von arcade-v1.
// Diese Datei wird nur in dieser Ebene geladen; die Kotia-Ebene (app.js) bleibt, wie sie ist.
//
// Die Box gibt jedem dieselben verschluesselten Nachrichten und dieselbe Schluesselliste (/api/arc/msgs); welche fuer uns
// sind und an wen wir schreiben, weiss nur dieser Tab. Gesendetes steht als eigene Kopie auf der Chain, an den eigenen
// Schluessel (wie arcade-v1). Gespeichert wird nichts, weder hier noch auf der Box.
import * as C from './crypto.js?v=17';
import * as W from './wallet.js?v=17';
import * as M from './arcmsg.js?v=3';
import * as G from './arcgroups.js?v=3';
import * as K from './kit.js?v=3';

export const NET = 'arctest';
export const NAME = 'ARCADE';
export const UNIT = 'tARC';

let X = null;   // was app.js mitgibt
export function setup(ctx) { X = ctx; }
const $ = (s) => document.querySelector(s);
const esc = (v) => X.esc(v);
const pep = (v) => X.pep(v);
const arc = () => X.me()?.arc || {};
export const mine = arc;
const get = (op, q) => X.api(`/api/arc/${op}${q ? `?${new URLSearchParams(q)}` : ''}`);
const post = (op, b) => X.api(`/api/arc/${op}`, b);
/** Senden; reisst dabei die Verbindung ab, sieht die Seite nach, statt es noch einmal zu senden (PB2). Nachrichten, Profil und Adressbuch
 *  bekommen keine eigene Zeile in der Activity: der Verlauf der Chain fasst sie je Tag zusammen */
const sendTx = (box, body, op = 'send', log = false) => K.sendTx(`/api/arc/${op}`, body, { chain: NET, note: (t) => X.msg(box, t, 'wait'), log });
/** Nur zeichnen, wenn sich etwas geaendert hat -> true, wenn gezeichnet wurde: was offen, getippt oder markiert ist, bleibt (LW3) */
function put(el, html) { if (el._html === html) return false; el._html = html; el.innerHTML = html; return true; }
/** Hier tippt gerade jemand, oder eine Rueckfrage steht offen */
const inUse = (el) => el.contains(document.activeElement) || !!el.querySelector('.ask');
const dot = (t) => (/[.!?]$/.test(t) ? t : `${t}.`);
/** Reicht es fuer eine Gebuehr? true, false, oder null: die Coins sind gerade nicht zu lesen (K2: ein stiller Knoten heisst nie "0") */
const rich = () => { const m = arc(); return m.confirmed + m.unconfirmed > 0 || (m.error ? null : false); };
/** Warum ein Knopf gesperrt ist: '' (ist er nicht), der Knoten schweigt, oder `need` */
const why = (need = `You need some ${UNIT} first.`) => (rich() ? '' : rich() === null ? `The ${NAME} node is not answering right now. Your coins are safe.` : need);

/** Der Stand auf der ARCADE-Chain: {address, tag, claiming, confirmed, unconfirmed, msgkey, height} */
export const load = () => get('me');

// ------------------------------------------------------------------ Unterschreiben
/** Der Schluessel der ARCADE-Adresse von Account 1 (m/44'/1'/0'/0/0), geprueft gegen die Adresse, die die Box nennt. Name, Nachrichten und
 *  der Ledger gehoeren dem ganzen Wallet: alles hier bezahlt Account 1 */
async function key() {
  const c = ((await X.loadParams()).chains || []).find((x) => x.chain === NET);
  if (!c) throw new Error('The ARCADE chain is not running on this arcade right now.');
  const k = W.keyFor(X.acct(), c, 'legacy');
  if (W.addressOf(c, 'legacy', k) !== arc().address) throw new Error('This address does not match your words – nothing sent.');
  return k;
}
/** OP_RETURN mit "arcd" + Nutzlast (hex), wie die Box ihn baut */
function record(payload) {
  const n = payload.length / 2, len = n < 0x4c ? n.toString(16).padStart(2, '0') : n < 0x100 ? `4c${n.toString(16).padStart(2, '0')}`
    : `4d${(n & 0xff).toString(16).padStart(2, '0')}${(n >> 8).toString(16).padStart(2, '0')}`;
  return `6a${len}${payload}`;
}
const DATA = '61726364000000c8';   // "arcd", Version 0, Art 200 (AnyData)
const MOST_FEE = 10000000;         // 0.1 tARC je Eintrag: mehr ist nur noetig, wer selbst einen hoeheren Satz waehlt
/** Groesse, wie die Box sie rechnet (arcpay.rs fee_for) */
const sizeOf = (tx) => 10 + 148 * tx.inputs.length + tx.outputs.reduce((n, o) => n + 9 + o.script.length / 2, 0);
/** Ein Angebot der Box unterschreiben: es darf nur genau diesen Eintrag tragen, der Rest geht an uns zurueck. `rate`: der
 *  gewaehlte Satz, `extra`: was der Eintrag selbst kostet (Bilder) */
function sign(offer, k, isRecord, rate, extra = 0) {
  const mine = W.scriptOf('legacy', k), { inputs, outputs, chain } = offer.tx;
  const others = outputs.filter((o) => o.script !== mine);
  const fee = inputs.reduce((n, i) => n + i.amount, 0) - outputs.reduce((n, o) => n + o.value, 0), most = Math.max(MOST_FEE, Math.ceil(sizeOf(offer.tx) * rate)) + extra;
  if (chain !== NET || others.length !== 1 || others[0].value !== 0 || !isRecord(others[0].script) || !(fee >= 0 && fee <= most)) {
    throw new Error('The box offered a different transaction – nothing signed.');
  }
  return { fee, hex: C.signTx(offer.tx, { priv: k.priv, pub: k.pub }) };
}
/** Bauen lassen, pruefen, in der Karte zeigen, senden. -> txid (Bilder: die Antwort samt `blob`) oder null (abgebrochen) */
async function write(box, op, body, isRecord, what, lines, yes, more = {}) {
  const k = await key(), fee = await K.feeFor(NET, {});
  let offer, s;
  for (let ok = 'again'; ok === 'again';) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
    X.msg(box, 'Building the transaction …', 'wait');
    offer = await post(op, { ...body, rate: fee.rate });
    X.msg(box, '', 'muted');
    if (offer.there) return offer;   // dieses Bild steht schon auf der Chain
    s = sign(offer, k, isRecord, fee.rate, more.extra);
    ok = await K.askFee(fee, (f) => X.confirmCard(box, what, [['Chain', `${NAME} (testnet)`], ...lines, ['Fee', `${pep(s.fee)} ${UNIT}`]], yes, { chain: NET, fee: f }));
    if (!ok) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return null; }
  }
  X.msg(box, 'Sending …', 'wait');
  const sent = await sendTx(box, { ...(more.send ? body : {}), offer: offer.offer, hex: s.hex }, more.send, more.log ? { fee: s.fee, ...more.log } : false);
  X.msg(box, '', 'muted');
  return more.send ? { ...sent, blob: offer.blob } : sent.txid;
}
/** Ein Stueck einer Nachricht bauen lassen, pruefen und senden -> txid */
async function piece(box, payload, k, rate) {
  const offer = await post('message', { payload, rate }), want = record(DATA + payload);
  return (await sendTx(box, { offer: offer.offer, hex: sign(offer, k, (s) => s === want, rate).hex })).txid;
}
const hexOf = (t) => C.bytesToHex(new TextEncoder().encode(t));

// ------------------------------------------------------------------ Der @name
/** Bis wann er gehoert: jede Nachricht und jeder Beitrag verlaengert ihn (13 Monate, die Regel des ARCADE-Ledgers). '' : weiss gerade niemand */
const until = () => { const t = arc().tag_until; return t ? new Date(t * 1000).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' }) : ''; };
/** Laeuft er bald ab, steht das oben in den Meldungen, bis er verlaengert ist */
function nameEnds() {
  const a = arc(), soon = a.tag && a.tag_until && a.tag_until * 1000 - Date.now() < 60 * 86400e3;
  if (a.address && !a.error) X.note?.live('arc-tag', soon ? { kind: 'wait', text: `@${a.tag} is yours until ${until()}. Any message or post renews it.` } : null);
}
let nameTimer = null;
export function nameBox() {
  const el = $('#names'), a = arc(), on = document.activeElement;
  nameEnds();
  if (!el || el.querySelector('.ask') || (on?.id === 'atn' && el.contains(on))) return;
  const head = `<h2>Your @name <span class="hx">${NAME}</span></h2>`;
  if (!a.address) { put(el, `<div class="box">${head}<p class="msg wait">${esc(a.error || 'Loading …')}</p></div>`); return; }
  if (a.tag) {
    put(el, `<div class="box">${head}<p class="name">@${esc(a.tag)}</p><p class="muted small">Others in the Arcade network write to it and pay to it.</p><p class="muted small">${until() ? `Yours until ${until()} · every message or post renews it.` : 'It stays yours as long as you use it.'}</p></div>`);
    return;
  }
  if (a.claiming) {
    put(el, `<div class="box">${head}<p class="name">@${esc(a.claiming)}</p><p class="msg wait">Being claimed – yours with the next block.</p></div>`);
    return;
  }
  const has = rich();
  if (!put(el, `<div class="box" id="atbox">${head}<p class="muted">You have none yet. With an @name people in the Arcade network can find you, write to you and pay you.</p>
    <label for="atn">Choose a name</label><div class="inrow"><span class="muted">@</span><input id="atn" autocapitalize="none" spellcheck="false" maxlength="24" placeholder="your name"><button type="button" class="alt sm" id="atgo" disabled>Claim</button></div>
    <p class="msg muted small" id="atm">2–24 of a–z, 0–9 and _</p>
    ${has ? '' : `<p class="msg wait small">${esc(why(`You need some ${UNIT} for the fee first (see First steps).`))}</p>`}</div>`)) return;
  let good = '';
  $('#atn').oninput = () => {
    clearTimeout(nameTimer);
    good = ''; $('#atgo').disabled = true;
    const v = $('#atn').value.trim().replace(/^@/, '').toLowerCase(), out = $('#atm');
    if (!v) { out.className = 'msg muted small'; out.textContent = '2–24 of a–z, 0–9 and _'; return; }
    nameTimer = setTimeout(async () => {
      let r;
      try { r = await get('name', { q: v }); } catch (e) { r = { reason: e.message }; }
      if (!out.isConnected || $('#atn').value.trim().replace(/^@/, '').toLowerCase() !== v) return;
      out.className = `msg ${r.ok ? 'ok' : 'err'} small`;
      out.textContent = r.ok ? `@${r.tag} is free ✓` : `@${v}: ${r.reason}`;
      good = r.ok ? r.tag : '';
      $('#atgo').disabled = !(good && has);
    }, 350);
  };
  $('#atn').onkeydown = (e) => { if (e.key === 'Enter' && !$('#atgo').disabled) $('#atgo').click(); };
  $('#atgo').onclick = () => run($('#atbox'), async (box) => {
    const tag = good;
    // INSC 01 03 Laenge Name (arcade-ledger tags.rs)
    const want = record(`${DATA}${hexOf('INSC')}0103${tag.length.toString(16).padStart(2, '0')}${hexOf(tag)}`);
    if (!await write(box, 'claim', { tag }, (s) => s === want, `Claim @${tag}?`, [['Name', `@${tag}`]], 'Claim', { log: { n: 0, kind: 'name', text: `Claim @${tag}` } })) return;
    X.toast(`@${tag} is being claimed – yours with the next block.`);
    document.activeElement?.blur();
    X.reload();
  });
}
/** Einen Knopf ausfuehren: nichts zeichnet dazwischen, Fehler stehen in der Box */
async function run(box, f) {
  X.setBusy(true);
  try { await f(box); } catch (e) { X.msg(box, e.message); } finally { X.setBusy(false); }
}

// ------------------------------------------------------------------ Erste Schritte
export function firstSteps() {
  const el = $('#steps'), a = arc();
  if (!el) return;
  if (!X.account1() || !a.address || rich() === null) { put(el, ''); return; }   // weiss gerade niemand, ob schon etwas da ist (K2)
  const has = rich();
  const steps = [
    { done: has, t: `Get ${UNIT}`, how: 'ask', btn: 'Copy message', and: '<button type="button" class="link" data-how="copy">Copy only my address</button>',
      note: `Testnet coins without value. There is no ${UNIT} faucet yet, so new people get their first ones from someone who already has some. “Copy message” gives you a ready sentence with your address to pass on.` },
    { done: !!a.tag, wait: !!a.claiming, t: 'Claim your @name', how: 'claim', btn: 'Claim', need: has },
    { done: keyOn(), wait: announced && !keyOn(), t: 'Turn on the messenger', how: 'msgs', btn: 'Go to messages', need: has },
    { done: X.opened(), t: 'Open your first app', how: 'apps', btn: 'Go to apps', need: true },
  ];
  if (steps.every((s) => s.done)) { put(el, ''); return; }
  if (!put(el, `<div class="box firststeps"><h2>First steps <span class="hx">${steps.filter((s) => s.done).length} of ${steps.length}</span></h2><ol class="steps">${steps.map((s, i) => `<li class="${s.done ? 'done' : s.wait ? 'wait' : ''}">
      <span class="ck" aria-hidden="true">${s.done ? '✓' : i + 1}</span><span class="st">${esc(s.t)}${s.wait ? ' <span class="tag wait">in progress</span>' : ''}${s.note && !s.done ? `<span class="muted small"><br>${esc(s.note)}${s.and ? ` ${s.and}` : ''}</span>` : ''}</span>
      ${s.done || s.wait ? '' : `<button type="button" class="alt sm" data-how="${s.how}" ${s.need === false ? `disabled title="You need some ${UNIT} first"` : ''}>${s.btn}</button>`}</li>`).join('')}</ol></div>`)) return;
  el.querySelectorAll('button[data-how]').forEach((b) => {
    b.onclick = () => {
      if (b.dataset.how === 'copy') X.copy(a.address, b);
      else if (b.dataset.how === 'ask') X.copy(`Hi! I am new in the Arcade network. Could you send a little ${UNIT} (testnet coins without value) to my address ${a.address}? Thank you!`, b);
      else if (b.dataset.how === 'claim') { X.showPanel('L'); $('#atn')?.focus(); }
      else { if (b.dataset.how === 'msgs') panel = 'R'; location.hash = b.dataset.how; }   // der Knopf dazu steht im Feld "Contact" (E20)
    };
  });
}

// ------------------------------------------------------------------ Messenger (arcade-v1)
const fresh = () => ({ next: '', rev: '', keys: [], book: null, sent: [], unseen: new Set(), told: new Set(), first: true, rest: null, contacts: [], cwait: new Map() });
let S = fresh();           // alles nur in diesem Tab
let conv = null;           // Schluessel (hex) des Gegenuebers, "g:" + Gruppe, oder null = Inbox
let makeGroup = false;     // die Mitte zeigt das Formular fuer eine neue Gruppe
let composeNew = false, query = '', announced = false, polling = null, sending = false;
let panel = '';            // welches Feld ein Sprung aus einem anderen Bereich zeigen soll
const draft = { to: '' }, talks = new Map();   // Gespraech ('' = Posteingang, '+' = neues) -> halb geschriebene Nachricht (E10)
const talk = () => (composeNew ? '+' : conv || '');   // zu welchem Gespraech das Schreibfeld gerade gehoert
export function reset() { S = fresh(); conv = null; composeNew = makeGroup = false; query = ''; announced = false; panel = ''; draft.to = ''; talks.clear(); F = null; form = null; seen = ''; pending.follow.clear(); pending.profile = null; known.clear(); found = []; }

const mk = () => X.acct().msg;   // {secret, pubkey}: aus den 12 Woertern, wie arcade-v1
const keyOn = () => !!arc().msgkey && arc().msgkey.pubkey === mk().pubkey;
/** Wer hinter einem Schluessel steht. Nennen mehrere Adressen denselben, gilt die, von der die Nachricht kam, sonst die aelteste */
function person(pub, from) {
  const all = S.keys.filter((k) => k.pubkey === pub);
  return all.find((k) => k.address === from) || all.sort((a, b) => a.height - b.height)[0] || null;
}
function label(pub, from) {
  if (pub === mk().pubkey) return 'Note to yourself';
  if (isGroup(pub)) return S.book?.find(pub.slice(2))?.name || 'Group';
  const p = person(pub, from), c = p && contactOf(p.address, p.tag);
  if (c && c.name !== `@${p.tag}`) return p.tag ? `${c.name} (@${p.tag})` : c.name;
  return p?.tag ? `@${p.tag}` : p ? `${p.address.slice(0, 10)}…` : `unknown (${pub.slice(0, 8)})`;
}
/** @name oder ARCADE-Adresse -> Eintrag der Schluesselliste; gesucht wird hier, die Box erfaehrt nicht, wer gemeint ist */
export function find(to) {
  const t = to.trim(), n = t.replace(/^@/, '').toLowerCase();
  return S.keys.find((k) => k.tag === n) || S.keys.find((k) => k.address === t) || null;
}
const text = (t) => (/^\u0000?arcade-group/.test(t || '') ? 'A group message this page cannot read.' : String(t || '').replace(/[\u0000-\u0008\u000b-\u001f]/g, ''));
const isGroup = (p) => String(p || '').startsWith('g:');
export const groupLine = (l) => (l.kind === 'left' ? 'left the group' : l.kind === 'update' ? 'changed the group’s details' : text(l.text));
function all() {
  const mails = S.book?.mails() || [], have = new Set(mails.map((x) => x.id)), me = mk().pubkey, at = (h) => (h === Infinity ? 'just now · waiting for the block' : `Block ${h.toLocaleString('en-US')}`);
  return [
    ...mails.map((x) => { const own = x.sender === me; return { in: !own, id: x.id, peer: own ? x.to || me : x.sender, from: own ? x.toAddress : x.from, text: text(x.text), file: x.file, when: at(x.h), sort: x.h }; }),
    ...S.sent.filter((x) => !have.has(x.id)).map((x) => ({ in: false, id: x.id, peer: x.peer, text: text(x.text), when: at(Infinity), sort: Infinity })),
    ...(S.book?.groups() || []).flatMap((g) => S.book.lines(g.root).map((l) => ({ in: l.from !== arc().address, id: l.id, peer: `g:${g.root}`, who: l.sender, from: l.from, kind: l.kind, text: groupLine(l), file: l.file, when: at(l.h), sort: l.h }))),
  ].map((x, n) => ({ ...x, n })).sort((a, b) => (a.sort === b.sort ? b.n - a.n : b.sort - a.sort));
}

/** Neue Nachrichten holen und probieren; -> Zahl der neuen fuer uns. Nie zweimal zugleich */
export function poll() { return (polling ??= fetchNew().finally(() => { polling = null; })); }
async function fetchNew() {
  const s = S;
  s.book ??= G.book(mk(), arc().address);
  if (s.first || s.cwait.size) await loadContacts().catch(() => {});
  let n = 0, r;
  do {
    r = await get('msgs', { after: s.next, rev: s.rev });
    if (s !== S) return 0;   // inzwischen abgemeldet
    if (r.keys) { s.keys = r.keys; s.rev = r.rev; }
    const had = roots(s), got = s.book.add(r.items);
    n += news(s, had, got);
    s.next = r.next;
  } while (r.more);
  const w = await waits(s);
  if (s !== S) return 0;
  s.first = false;
  return n + w.n;
}
const roots = (s) => new Set(s.book.groups().map((g) => g.root));
/** Zahl der neuen fuer uns; jede zaehlt einmal, auch wenn sie erst wartet und dann in einem Block steht */
function news(s, had, got) {
  const ids = [...got.filter((e) => e.sender !== mk().pubkey).map((e) => e.id), ...s.book.groups().filter((g) => !had.has(g.root) && g.creator !== mk().pubkey).map((g) => `g:${g.root}`)].filter((id) => !s.told.has(id));
  ids.forEach((id) => { s.told.add(id); if (!s.first) s.unseen.add(id); });
  return s.first ? 0 : ids.length;
}
/** Was im Mempool wartet (Nutzer 2026-12-24): die Box gibt jedem dieselbe Liste. Ohne Antwort bleibt alles, wie es ist */
async function waits(s) {
  let r;
  try { r = await get('waiting'); } catch { return { n: 0 }; }
  if (s !== S) return { n: 0 };
  const had = roots(s), w = s.book.waiting(r.items);
  return { n: news(s, had, w.fresh), gone: w.gone, changed: w.changed };
}
/** Bei offenem Messenger alle paar Sekunden: nur das Wartende; ist etwas davon weg, gleich nach dem Block sehen */
export async function quick() {
  if (polling || S.first || !S.book) return;
  const w = await waits(S);
  const n = w.n + (w.gone ? await poll().catch(() => 0) : 0);
  if (n) X.arrived(n);
  if (n || w.changed || w.gone) showList();
}
/** Vom Takt der Seite: neue melden, Liste nachziehen */
export async function tick() {
  let n;
  canWrite(); ownKey();
  try { n = await poll(); } catch { return; }
  if (n) X.arrived(n);
  showList();
  // Leute: nachziehen, was ein neuer Block bringt; nie, waehrend jemand tippt
  if ($('#pform') && (!F || pending.profile != null || pending.follow.size || S.cwait.size) && !X.P.L.contains(document.activeElement) && !X.P.R.contains(document.activeElement)) loadPeople();
}

export async function area() {
  X.layout('msgs', ['Conversations', 'Chat', 'Contact'], panel || (talk() || makeGroup ? 'M' : 'L'));
  const { P } = X;
  let jump = panel === 'M';
  panel = '';
  P.L.innerHTML = `<div class="box"><h2>Conversations</h2>
      <input id="cq" type="search" placeholder="Search" value="${esc(query)}" aria-label="Search conversations">
      <div class="row tight"><button type="button" class="alt wide" id="newc">+ New conversation</button><button type="button" class="alt wide" id="newg" disabled>+ New group</button></div>
      <div id="rest"></div>
      <div id="convs"><p class="muted">Searching …</p></div></div>`;
  P.M.innerHTML = `<div class="box chatbox"><h2 id="chath">Inbox</h2><div id="arclist" class="chat"><p class="muted">Looking for your messages …</p></div></div>
    <div class="box composer" id="msgbox">
      <div id="towrap"><label for="to">To</label><input id="to" autocapitalize="none" spellcheck="false" placeholder="@name or ${NAME} address"><p class="msg muted small" id="tom"></p></div>
      <label for="tx" class="sr">Message</label><textarea id="tx" rows="3" maxlength="7000" placeholder="Write a message …"></textarea>
      <div class="row"><button type="button" id="snd" disabled>Send</button><span class="muted small grow">Encrypted on the ${NAME} chain; only the recipient can read it. Small fee in ${UNIT}.</span></div>
      <p class="wait small note hidden" id="needs"></p></div>`;
  P.R.innerHTML = '<div id="peer"></div><div class="box" id="annbox"></div>';
  $('#to').value = draft.to;
  $('#to').oninput = () => { draft.to = $('#to').value; checkTo(); };
  // je Gespraech ein eigener Entwurf: was fuer A geschrieben ist, geht nie an B (E10)
  $('#tx').oninput = () => { const t = $('#tx'); if (t.value) talks.set(t.dataset.at || '', t.value); else talks.delete(t.dataset.at || ''); };
  $('#tx').onkeydown = (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $('#snd').click(); } };
  $('#cq').oninput = () => { query = $('#cq').value; showList(); };
  $('#newg').onclick = () => { conv = null; composeNew = false; makeGroup = true; showList(); X.showPanel('M'); $('#gn')?.focus(); };
  $('#newc').onclick = () => { conv = null; makeGroup = false; composeNew = true; showList(); X.showPanel('M'); $('#to').value = draft.to = ''; $('#to').focus(); };
  $('#snd').onclick = async () => { sending = true; $('#snd').disabled = true; try { await run($('#msgbox'), send); } finally { sending = false; canWrite(); } };
  ownKey();
  canWrite();
  const list = $('#arclist'), draw = () => { showList(); checkTo(); if (jump) $('#tx').focus(); jump = false; };
  if (!S.first) draw();   // sofort, was der Tab schon weiss; das Neue kommt still dazu (E19)
  try { await poll(); } catch (e) { if (S.first && list.isConnected) put(list, `<p class="msg wait">${esc(e.message)}</p>`); return; }
  if (list.isConnected) draw();
}
/** Schreiben kostet eine kleine Gebuehr: Knoepfe und Satz nach dem, was gerade da ist */
function canWrite() {
  const p = $('#needs'), t = why(`To write you need some ${UNIT} (Wallet → First steps).`);
  if (!p || sending) return;
  $('#snd').disabled = $('#newg').disabled = !!t;
  p.textContent = t;
  p.classList.toggle('hidden', !t);
}

// Rechts unten: der eigene Schluessel, einmal veroeffentlicht
function ownKey() {
  const el = $('#annbox'), a = arc();
  if (!el || el.querySelector('.ask')) return;
  const need = why(`You need some ${UNIT} for the fee first (Wallet → First steps).`), state = keyOn() ? 'on' : announced ? 'wait' : 'off';
  if (!put(el, `<h2>Messenger</h2>${state === 'on' ? `<p class="msg ok">On – people write to ${a.tag ? `@${esc(a.tag)}` : 'your ARCADE address (claim an @name to be found by name)'}.</p>`
    : state === 'wait' ? '<p class="msg wait">Your key is on its way – with the next block people can write to you.</p>'
      : `${a.msgkey ? '<p class="msg wait">Another messenger key is published for your address. This page cannot read messages sealed to that one.</p>' : '<p class="muted">So that people can write to you, publish your messenger key on the chain once.</p>'}
        <div class="row"><button type="button" id="ann" ${need ? 'disabled' : ''}>${a.msgkey ? 'Publish my key' : 'Turn on messenger'}</button></div>${need ? `<p class="wait small note">${esc(need)}</p>` : ''}`}`)) return;
  if ($('#ann')) $('#ann').onclick = () => run(el, async (box) => {
    // "arcm" 01 03 Schluessel 01 eigene Adresse: damit faengt der Eintrag an, dahinter steht das Profil
    const start = `${DATA}${hexOf('arcm')}0103${mk().pubkey}01${C.bytesToHex((await key()).h160)}`;
    const ok = (s) => s.startsWith('6a') && [4, 6, 8].includes(s.indexOf(start));
    if (!await write(box, 'announce', { pubkey: mk().pubkey }, ok, 'Publish your messenger key?', [['Key', `${mk().pubkey.slice(0, 16)}…`]], 'Publish')) return;
    announced = true;
    X.toast('Sent – from the next block on, people can write to you.');
    ownKey();
  });
}

const NOT_FOUND = 'is not in the messenger: no such name, or it is not turned on there';
function checkTo() {
  const el = $('#tom'), v = $('#to')?.value.trim();
  if (!el) return;
  const k = v ? find(v) : null;
  el.className = `msg ${!v ? 'muted' : k ? 'ok' : 'err'} small`;
  el.textContent = !v || S.first ? '' : k ? `${k.tag ? `@${k.tag}` : k.address} found ✓` : `${v} ${NOT_FOUND}.`;
}

const PARTS = 10;   // mehr Eintraege je Fassung sendet auch arcade-v1 nicht
async function send(box) {
  const body = $('#tx').value.trim(), to = $('#to').value.trim(), toKey = conv && !composeNew ? conv : null, at = talk();
  // gesendet: dieser Entwurf ist fertig; wer inzwischen woanders schreibt, behaelt dort seinen Text
  const done = () => { talks.delete(at); if ($('#tx')?.dataset.at === at) $('#tx').value = ''; };
  if (!toKey && !to) return X.msg(box, 'To whom? Please enter an @name.');
  if (!body) return X.msg(box, 'Please write a message.');
  if (isGroup(toKey)) {
    const ids = await groupSay(box, group(toKey.slice(2)), body);
    if (ids) { done(); X.toast(ids.length > 1 ? 'Sent – arrives with the next block.' : 'Sent.'); }
    return showList();
  }
  X.msg(box, 'Encrypting …', 'wait');
  await poll();   // den neuesten Schluessel nehmen
  const p = toKey ? person(toKey) : find(to);
  if (!p) return X.msg(box, toKey ? 'This sender has not published a key – an answer is not possible.' : `${to} ${NOT_FOUND}.`);
  const me = mk(), self = p.pubkey === me.pubkey, who = self ? 'yourself' : p.tag ? `@${p.tag}` : p.address;
  const theirs = M.sealTo(me, p.pubkey, M.plain(body)), copy = self ? [] : M.sealTo(me, me.pubkey, M.copyBody(body, p.pubkey, p.address));
  if (theirs.length > PARTS || copy.length > PARTS) return X.msg(box, 'The message is too long – please split it.');
  const list = [...theirs, ...copy], k = await key(), fee = await K.feeFor(NET, {});
  for (let ok = 'again'; ok === 'again';) {
    const q = await post('quote', { payloads: list, rate: fee.rate });
    X.msg(box, '', 'muted');
    ok = await K.askFee(fee, (f) => X.confirmCard(box, `Send message to ${who}?`, [['Chain', `${NAME} (testnet)`], ['Length', `${[...body].length} characters`],
      ['Transactions', self ? String(list.length) : `${list.length} (${theirs.length} for ${who}, ${copy.length} as your own copy)`], ['Fee', `about ${pep(q.fee)} ${UNIT}`]], 'Send', { chain: NET, fee: f }));
    if (!ok) return X.msg(box, 'Cancelled. Nothing was sent.', 'muted');
  }
  const ids = [], end = K.begin('Sending a message …');
  try {
    for (const payload of list) {
      X.msg(box, `Sending ${ids.length + 1} of ${list.length} …`, 'wait');
      ids.push(await piece(box, payload, k, fee.rate));
    }
  } catch (e) {
    if (ids.length < theirs.length) throw new Error(ids.length ? `Only ${ids.length} of ${list.length} transactions went out, so ${who} cannot read the message. ${e.message}` : e.message);
    X.toast(`Sent to ${who}, but your own copy did not go out completely (${e.message}): only this tab shows the message.`, 'err');
  } finally { end(); }
  // v1 fuehrt Gesendetes unter der ersten Transaktion der eigenen Kopie
  S.sent.push({ id: (self ? ids[0] : ids[theirs.length]) || ids[0], peer: p.pubkey, text: body });
  done();
  X.msg(box, '', 'muted');
  X.toast(`Sent to ${who}${theirs.length > 1 ? ' – arrives with the next block' : ''}.`);   // eine lange liest der andere erst aus den Bloecken
  draft.to = '';
  if (at === '+' && talk() === '+') { composeNew = false; conv = p.pubkey; if ($('#to')) $('#to').value = ''; }
  showList();
}

function showList() {
  const el = $('#arclist');
  if (!el) return;
  const rows = all(), by = new Map(), gs = S.book?.groups() || [];
  if (isGroup(conv) && !gs.some((g) => `g:${g.root}` === conv)) conv = null;   // ausgetreten
  for (const g of gs) by.set(`g:${g.root}`, { n: 0, last: null, unseen: S.unseen.has(`g:${g.root}`) ? 1 : 0 });
  for (const r of rows) { const c = by.get(r.peer) || { n: 0, last: r, unseen: 0, from: r.from }; c.last ||= r; c.n++; if (S.unseen.has(r.id)) c.unseen++; by.set(r.peer, c); }
  if (conv && !composeNew) { for (const r of rows) if (r.peer === conv) S.unseen.delete(r.id); S.unseen.delete(conv); }   // angesehen
  const q = query.trim().toLowerCase(), names = new Map([...by].map(([p, c]) => [p, label(p, c.from)])), cv = $('#convs');
  const list = [...by].filter(([p, c]) => !q || names.get(p).toLowerCase().includes(q) || (c.last?.text || '').toLowerCase().includes(q));
  if (put(cv, by.size
    ? `<div class="list convs" data-keys><button type="button" class="li conv ${conv || composeNew ? '' : 'on'}" data-k="" data-w=""><span><b>Inbox</b><span class="muted small">all messages</span></span><span class="tag">${rows.length}</span></button>${list.map(([p, c]) => `<button type="button" class="li conv ${conv === p && !composeNew ? 'on' : ''} ${c.unseen && conv !== p ? 'new' : ''}" data-k="${esc(p)}" data-w="${esc(p)}"><span><b>${esc(names.get(p))}</b><span class="muted small">${esc(c.last ? c.last.text.slice(0, 40) : 'group, nothing written yet')}</span></span><span class="tag">${c.unseen && conv !== p ? `${c.unseen} new` : c.n}</span></button>`).join('')}</div>
      ${list.length ? '' : '<p class="muted small">No conversation matches the search.</p>'}`
    : '<div class="empty"><p class="muted">No conversations yet.</p><p class="muted small">Write to someone – with “+ New conversation”.</p></div>')) cv.querySelectorAll('.conv').forEach((b) => { b.onclick = () => { conv = b.dataset.w || null; composeNew = makeGroup = false; showList(); X.showPanel('M'); if (conv) $('#tx')?.focus(); }; });
  const chat = !!conv && !composeNew;
  $('#chath').textContent = makeGroup ? 'New group' : composeNew ? 'New conversation' : chat ? names.get(conv) || label(conv) : 'Inbox';
  $('#towrap').classList.toggle('hidden', chat);
  $('#msgbox').classList.toggle('hidden', makeGroup);
  restBox();
  const tx = $('#tx'), at = talk(), other = tx.dataset.at !== at;
  if (other) { tx.dataset.at = at; tx.value = talks.get(at) || ''; }
  if (makeGroup) { el.classList.remove('thread'); if (!$('#gform')) groupForm(el); peer(false); return; }
  // ein neues Gespraech beginnt unten; wer weiter oben liest, bleibt dort (LW3)
  const { M: pane } = X.P, down = other || pane.scrollHeight - pane.scrollTop - pane.clientHeight < 80;
  const show = chat ? rows.filter((r) => r.peer === conv).reverse() : composeNew ? [] : rows;
  el.classList.toggle('thread', chat);
  if (composeNew) put(el, '<p class="muted">To whom? Enter an @name below and start writing.</p>');
  else if (!show.length) put(el, '<div class="empty"><p>No messages yet.</p><p class="muted">Write to someone – with “+ New conversation”. When someone writes to you, it shows up here.</p></div>');
  else if (put(el, show.map((r) => `<div class="m ${r.in ? 'in' : 'out'}">${chat ? (isGroup(conv) && r.in ? `<div class="mh"><b>${esc(label(r.who, r.from))}</b></div>` : '') : `<div class="mh"><b>${isGroup(r.peer) ? `${r.in ? `${esc(label(r.who, r.from))} in` : 'to the group'} ` : r.in ? 'from ' : 'to '}${esc(names.get(r.peer))}</b></div>`}
      <div class="mt">${r.kind && r.kind !== 'line' ? `<i>${esc(r.text)}</i>` : esc(r.text)}${r.file ? `<p class="muted">[Attachment: ${esc(r.file.name)} – cannot be opened here yet]</p>` : ''}</div>
      <div class="mw">${esc(r.when)}${chat ? '' : ` · <button type="button" class="link op" data-w="${esc(r.peer)}">${r.in && !isGroup(r.peer) ? 'Reply' : 'Open'}</button>`}</div></div>`).join(''))) {
    el.querySelectorAll('.op').forEach((b) => { b.onclick = () => { conv = b.dataset.w; showList(); $('#tx')?.focus(); }; });
  }
  if (chat && down) requestAnimationFrame(() => { pane.scrollTop = pane.scrollHeight; });
  peer(chat);
  X.stats([['Conversations', String(by.size), ''], ['Unread', String([...by.values()].reduce((n, c) => n + c.unseen, 0)), ''], ['Messenger', keyOn() ? 'on' : announced ? 'soon' : 'off', '']]);
}

// Rechts oben: das Gegenueber
function peer(chat) {
  const el = $('#peer');
  if (chat && isGroup(conv)) return groupPanel(el, S.book.find(conv.slice(2)));
  el.dataset.g = '';
  if (!chat) { put(el, '<div class="box"><h2>Contact</h2><p class="muted">Pick a conversation – this shows who you are writing with.</p></div>'); return; }
  const last = all().find((r) => r.peer === conv), p = person(conv, last?.from), self = conv === mk().pubkey;
  if (put(el, `<div class="box"><h2>Contact</h2><p class="name small-name">${esc(label(conv, last?.from))}</p>
    <div class="kv">${p ? `<b>Address</b><span class="mono small brk">${esc(p.address)}</span>` : ''}<b>Key</b><span class="mono small brk">${esc(conv.slice(0, 16))}…</span>
    <b>Messenger</b><span>${p ? '<span class="tag ok">on</span>' : '<span class="muted small">no key published – you cannot answer</span>'}</span></div>
    ${p && !self ? `<div class="row"><button type="button" class="alt" id="paypeer">Send ${UNIT} to ${esc(label(conv, last?.from))}</button></div>` : ''}</div>`) && $('#paypeer')) $('#paypeer').onclick = () => X.pay(p.tag ? `@${p.tag}` : p.address);
}

// ------------------------------------------------------------------ Viele Eintraege hintereinander
// Die Chain nimmt nur 25 unbestaetigte Transaktionen eines Absenders hintereinander. Mehr geht in Schueben hinaus, der naechste
// nach dem naechsten Block; bricht etwas ab, bleibt der Rest in diesem Tab und laesst sich nachholen.
const BATCH = 20, HOLD = 40 * 60 * 1000;
const batches = (l) => Array.from({ length: Math.ceil(l.length / BATCH) }, (_, i) => l.slice(i * BATCH, (i + 1) * BATCH));
async function push(box, task, ids) {
  const n = task.payloads.length, k = await key(), end = K.begin('Sending messages …');
  try {
    // riss beim letzten Mal die Verbindung ab: erst nachsehen, ob dieses Stueck doch hinausging
    if (task.maybe && await K.wentOut(NET, task.maybe)) ids.push(task.maybe);
    task.maybe = '';
    while (ids.length < n) {
      const next = task.payloads.slice(ids.length, ids.length + BATCH);
      for (const until = Date.now() + HOLD; ;) {
        try { await post('quote', { payloads: next, rate: task.rate }); break; } catch (e) {
          if (e.moved || e.status !== 409 || !ids.length || Date.now() > until) throw e;
          X.msg(box, `${ids.length} of ${n} sent – the rest follows with the next block. Please keep this tab open …`, 'wait');
          end.say(`${ids.length} of ${n} messages sent, the rest follows with the next block`);
          await new Promise((ok) => setTimeout(ok, 10000));
        }
      }
      for (const payload of next) {
        X.msg(box, `Sending ${ids.length + 1} of ${n} …`, 'wait');
        end.say(`Sending message ${ids.length + 1} of ${n} …`);
        ids.push(await piece(box, payload, k, task.rate));
      }
    }
  } catch (e) {
    if (e.unsure) task.maybe = e.txid || '';
    if (ids.length >= task.need) task.note(ids);
    if (!ids.length && !e.unsure) throw e;
    S.rest = { task, ids };
    restBox();
    throw new Error(`Only ${ids.length} of ${n} transactions went out for sure. ${dot(e.message)} The rest can be sent from the Messages area.`);
  } finally { end(); }
  task.note(ids);
  S.rest = null;
  X.msg(box, '', 'muted');
  return ids;
}
/** Karte mit den Gesamtkosten, dann senden. -> txids oder null (abgebrochen) */
async function transmit(box, task, title, lines, yes) {
  if (S.rest) throw new Error('Something from before has not gone out completely yet – please send the rest first (Messages).');
  X.msg(box, 'Encrypting …', 'wait');
  await key();
  const n = task.payloads.length, parts = batches(task.payloads), blocks = parts.length, fee = await K.feeFor(NET, {});
  let cost;
  for (let ok = 'again'; ok === 'again';) {
    let have = 0;
    cost = 0;
    for (const b of parts) { const q = await post('quote', { payloads: b, rate: fee.rate }); cost += q.fee; have = q.have; }
    if (have < cost) throw new Error(`Not enough ${UNIT}: about ${pep(cost)} needed, ${pep(have)} there. Nothing was sent.`);
    X.msg(box, '', 'muted');
    ok = await K.askFee(fee, (f) => X.confirmCard(box, title, [['Chain', `${NAME} (testnet)`], ...lines, ['Transactions', blocks > 1 ? `${n}, over about ${blocks} blocks` : String(n)], ['Fee', `about ${pep(cost)} ${UNIT}`]], yes, { chain: NET, fee: f }));
    if (!ok) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return null; }
  }
  task.rate = fee.rate;
  const ids = await push(box, task, []);
  return Object.assign(ids, { fee: cost });
}
function restBox() {
  const el = $('#rest'), r = S.rest;
  if (!el || el.querySelector('.msg.wait')) return;
  const left = r ? r.task.payloads.length - r.ids.length : 0;
  if (!put(el, r ? `<p class="note wait small">${left} transaction${left === 1 ? '' : 's'} for “${esc(r.task.g.name)}” did not go out.</p><div class="row tight"><button type="button" class="sm" id="restgo">Send the rest</button><button type="button" class="link" id="restno">Forget it</button></div>` : '') || !r) return;
  $('#restgo').onclick = () => run(el, async (box) => { await push(box, r.task, r.ids); el._html = null; restBox(); X.toast('Everything is out now.'); showList(); });
  $('#restno').onclick = () => { S.rest = null; restBox(); };
}

// ------------------------------------------------------------------ Nachrichten von Seite zu Seite (arcade.node, app/doors.js)
export const nodeMost = M.API_MOST;
export const myKey = () => mk().pubkey;
export async function nodeSend(box, to, t) {
  const p = person(to), payloads = M.sealApi(mk(), to, M.plain(t));
  return transmit(box, { payloads, need: 1, note() {}, g: { name: 'another arcade' } }, 'Send a sealed message to another arcade?',
    [['To', p ? (p.tag ? `@${p.tag}` : p.address) : `the key ${to.slice(0, 16)}…`], ['Text', t.length > 300 ? `${t.slice(0, 300)}…` : t]], 'Send');
}
/** Was andere Arcades so an uns versiegelten, soweit es in einem Block steht */
export const nodeMails = () => (S.book?.mails() || []).filter((e) => e.stamp != null && e.sender !== mk().pubkey && Number.isFinite(e.h));
export const sealNote = (o) => M.sealContact(mk(), o);
export const openNote = (hex) => M.openContact(mk(), hex);

// ------------------------------------------------------------------ Gruppen (arcgroups.js; Format von arcade-v1)
export function group(id) { const g = S.book?.find(id); if (!g || g.mineLeft) throw new Error('not a group of yours'); return g; }
export const groups = () => S.book?.groups() || [];
export const groupLines = (g) => S.book.lines(g.root);
export const isAdmin = (g) => G.isAdmin(g, mk().pubkey);
export const roomOf = (g) => M.liveRoom(g.key);
export const sealLive = (g, t) => M.sealLive(g.key, t);
export const openLive = (g, t) => M.openLive(g.key, t);
/** @namen oder Adressen -> Mitglieder; jeder braucht einen veroeffentlichten Messenger-Schluessel */
function members(list) {
  const out = [];
  for (const w of list.map((x) => String(x || '').trim()).filter(Boolean)) {
    const k = find(w);
    if (!k) throw new Error(`${w} ${NOT_FOUND}.`);
    if (k.pubkey !== mk().pubkey && !out.some((m) => m.key === k.pubkey)) out.push({ tag: k.tag || null, key: k.pubkey, address: k.address });
  }
  if (out.length > G.MOST) throw new Error(`At most ${G.MOST} people at a time.`);
  return out;
}
const split = (t) => t.split(/[\s,;]+/).filter(Boolean);
const people_ = (l) => l.map((m) => (m.tag ? `@${m.tag}` : m.address)).join(', ');
/** Wer Zeilen dieser Gruppe lesen will, braucht seinen eigenen Schluessel auf der Chain: sonst kann ihn niemand einladen */
export async function groupCreate(box, name, who, about = '') {
  const list = members(who), task = S.book.create(name, list, about, arc().tag);
  if (!keyOn() && !announced) throw new Error('Please turn on the messenger first (Messages), so that others can answer you.');
  return await transmit(box, task, `Create the group “${task.g.name}”?`, [['Members', list.length ? `${people_(list)} and you` : 'only you for now']], 'Create') ? S.book.find(task.g.id) : null;
}
export async function groupAdd(box, g, who) {
  const list = members(who);
  if (!list.length) throw new Error('Whom? Please enter an @name.');
  const mine = arc().tag ? `@${arc().tag}` : arc().address;
  const task = S.book.invite(g, list, (added) => `${mine} added ${people_(added)}`);
  return await transmit(box, task, `Add ${people_(list)} to “${g.name}”?`, [['They can read', 'everything ever written in this group']], 'Add') ? S.book.find(g.root) : null;
}
export async function groupRemove(box, g, keys) {
  const gone = g.members.filter((m) => keys.includes(m.key));
  return await transmit(box, S.book.remove(g, keys), `Remove ${people_(gone)} from “${g.name}”?`, [['What happens', 'everyone left gets a new group key; what was written so far stays readable for those removed']], 'Remove') ? S.book.find(g.root) : null;
}
export const groupLeave = (box, g) => transmit(box, S.book.leave(g), `Leave “${g.name}”?`, [['Visible', 'the members see that you left']], 'Leave');
export const groupSay = (box, g, t) => {
  const task = S.book.say(g, t);
  if (task.payloads.length > PARTS) throw new Error('The message is too long – please split it.');
  return transmit(box, task, `Send to “${g.name}”?`, [['Text', t.length > 200 ? `${t.slice(0, 200)}…` : t], ['Members', String(g.members.length - g.left.size)]], 'Send');
};

function groupForm(el) {
  el._html = null;
  el.innerHTML = `<div id="gform"><p class="muted">A group has its own key: only its members can read what is written in it. They all need an @name and the messenger turned on.</p>
    <label for="gn">Name of the group</label><input id="gn" maxlength="60">
    <label for="gw">Members</label><input id="gw" autocapitalize="none" spellcheck="false" placeholder="@name, @name …"><p class="msg muted small" id="gwm"></p>
    ${S.contacts.length ? `<div class="row tight" id="gpick">${contactRows().filter((c) => c.tag && find(`@${c.tag}`)).slice(0, 20).map((c) => `<button type="button" class="alt sm" data-t="@${esc(c.tag)}">+ ${esc(c.name)}</button>`).join('')}</div>` : ''}
    <label for="gd">Description (optional)</label><textarea id="gd" rows="2" maxlength="500"></textarea>
    <div class="row"><button type="button" id="gmk">Create group</button><button type="button" class="alt" id="gno">Cancel</button></div></div>`;
  const check = () => {
    const l = split($('#gw').value), bad = l.filter((w) => !find(w)), m = $('#gwm');
    m.className = `msg ${bad.length ? 'err' : l.length ? 'ok' : 'muted'} small`;
    m.textContent = bad.length ? `${bad.join(', ')} ${bad.length > 1 ? 'are' : 'is'} not in the messenger` : l.length ? `${l.length} found ✓` : 'You can add people later, too.';
  };
  check();
  $('#gw').oninput = check;
  el.querySelectorAll('#gpick button').forEach((b) => { b.onclick = () => { const l = split($('#gw').value); if (!l.includes(b.dataset.t)) l.push(b.dataset.t); $('#gw').value = l.join(', '); check(); }; });
  $('#gno').onclick = () => { makeGroup = false; showList(); };
  $('#gmk').onclick = () => run(el.closest('.box'), async (box) => {
    const g = await groupCreate(box, $('#gn').value, split($('#gw').value), $('#gd').value);
    if (!g) return;
    makeGroup = false; conv = `g:${g.root}`;
    X.toast(`“${g.name}” is on its way – the others see it with the next block.`);
    showList();
  });
}
/** Rechts: Mitglieder und was man mit der Gruppe tun kann */
function groupPanel(el, g) {
  const boss = isAdmin(g), list = g.members.filter((m) => !g.left.has(m.address)), can = rich();
  const sum = JSON.stringify([g.id, list, g.v1, boss, can, S.keys.length, S.contacts.length]);
  // nichts Neues, oder hier hat jemand etwas angefangen: stehen lassen
  if (el.dataset.g === sum || el.querySelector('.ask') || (el.dataset.g && el.dataset.root === g.root && K.typedIn(el))) return;
  el.dataset.g = sum; el.dataset.root = g.root; el._html = null;
  el.innerHTML = `<div class="box" id="gbox"><h2>Group <span class="hx">${list.length}</span></h2><p class="name small-name">${esc(g.name)}</p>${g.v1.description ? `<p class="pbio">${esc(g.v1.description)}</p>` : ''}
    <div class="list">${list.map((m) => `<div class="li"><span>${esc(m.key === mk().pubkey ? `${arc().tag ? `@${arc().tag}` : 'You'}` : label(m.key, m.address))}${m.key === mk().pubkey ? ' <span class="tag">you</span>' : ''}${G.isAdmin(g, m.key) ? ' <span class="tag ok">admin</span>' : ''}</span>${boss && m.key !== mk().pubkey ? `<button type="button" class="link grm" data-k="${m.key}" ${can ? '' : 'disabled'}>Remove</button>` : ''}</div>`).join('')}</div>
    <label for="gadd">Add people</label><div class="inrow"><input id="gadd" autocapitalize="none" spellcheck="false" placeholder="@name"><button type="button" class="alt sm" id="gago" ${can ? '' : 'disabled'}>Add</button></div>
    ${boss ? `<details><summary>Description</summary><textarea id="gdesc" rows="3" maxlength="500" aria-label="Description">${esc(g.v1.description)}</textarea><div class="row"><button type="button" class="alt sm" id="gds" ${can ? '' : 'disabled'}>Save description</button></div></details>` : ''}
    <div class="row"><button type="button" class="alt" id="gout" ${can ? '' : 'disabled'}>Leave group</button></div></div>`;
  K.remember(el);
  const box = $('#gbox'), redo = () => { el.dataset.g = ''; showList(); };
  el.querySelectorAll('.grm').forEach((b) => { b.onclick = () => run(box, async () => { if (await groupRemove(box, g, [b.dataset.k])) { X.toast('Removed – everyone left gets the new key with the next block.'); redo(); } }); });
  $('#gago').onclick = () => run(box, async () => { await poll(); if (await groupAdd(box, S.book.find(g.root), split($('#gadd').value))) { X.toast('Invited – they see the group with the next block.'); redo(); } });
  $('#gadd').onkeydown = (e) => { if (e.key === 'Enter') $('#gago').click(); };
  if ($('#gds')) $('#gds').onclick = () => run(box, async () => {
    const description = $('#gdesc').value.trim();
    if (await transmit(box, S.book.update(g, { description }), `Change the description of “${g.name}”?`, [['Description', description || 'none']], 'Save')) { X.toast('Saved – the others see it with the next block.'); redo(); }
  });
  $('#gout').onclick = () => run(box, async () => { if (await groupLeave(box, g)) { conv = null; X.toast(`You left “${g.name}”.`); redo(); } });
}

// ------------------------------------------------------------------ Adressbuch (A:// Eintraege 4 und 5 auf ARCADE, wie arcade-v1)
// Jeder Eintrag steht versiegelt auf der Chain, an den eigenen Schluessel. Namen und Schluessel der Leute kommen aus der Liste,
// die jeder gleich bekommt; so erfaehrt auch die Box nicht, wer im Adressbuch steht.
async function loadContacts() {
  const s = S, { rows } = await get('contacts');
  if (s !== S) return;
  for (const [id, w] of s.cwait) { const r = rows.find((x) => x.id === id); if (w.gone ? !r : r?.c === w.c) s.cwait.delete(id); }
  s.contacts = rows.map((r) => { const e = M.openContact(mk(), r.c); return e && { ...e, id: r.id }; }).filter(Boolean);
}
/** Das Adressbuch mit dem, was noch auf den Block wartet: {id, name, tag, address, note, wait} */
export function contactRows() {
  const m = new Map(S.contacts.map((c) => [c.id, c]));
  for (const [id, w] of S.cwait) { if (w.gone) m.delete(id); else m.set(id, { ...w.entry, id, wait: true }); }
  return [...m.values()].map((c) => {
    const a = typeof c.addresses?.arcade === 'string' ? c.addresses.arcade : '', t = typeof c.tag === 'string' ? c.tag : '';
    const live = S.keys.find((k) => (a ? k.address === a : k.tag === t));
    return { id: c.id, name: String(c.name || (t && `@${t}`) || '?').slice(0, 64), tag: live?.tag || (live ? '' : t), address: a || live?.address || '', note: String(c.note || '').slice(0, 800), wait: !!c.wait, raw: c };
  }).sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
}
export const contactOf = (address, tag) => contactRows().find((c) => (c.address ? c.address === address : !!tag && c.tag === tag)) || null;
const bookRecord = (op, hex) => record(`${DATA}${hexOf('A://')}1${op}${hex}`);
export async function contactSave(box, { id, name, tag, address, note, raw }) {
  name = name.trim();
  if (!name) throw new Error('A contact needs a name.');
  const entry = { ...(raw || {}), name, tag: tag || null, addresses: { ...(raw?.addresses || {}), arcade: address }, note: (note || '').trim(), home: raw?.home ?? null };
  delete entry.id; delete entry.wait;
  if (utf8(JSON.stringify(entry)).length > 840) throw new Error('This entry is too long – please shorten the note.');
  const to = id || M.newId(), sealed = M.sealContact(mk(), entry), want = bookRecord(4, to + sealed);
  const tx = await write(box, 'contact', { id: to, sealed }, (s) => s === want, id ? `Change ${name} in your address book?` : `Add ${name} to your address book?`,
    [['Name', name], ['Who', tag ? `@${tag}` : address], ['Note', entry.note.length > 80 ? `${entry.note.slice(0, 80)}…` : entry.note || '–'], ['Visible', 'only to you: the entry is encrypted']], 'Save');
  if (tx) S.cwait.set(to, { entry, c: sealed });
  return tx;
}
export async function contactDrop(box, c) {
  const want = bookRecord(5, c.id);
  const tx = await write(box, 'contact', { id: c.id, remove: true }, (s) => s === want, `Remove ${c.name} from your address book?`, [['Who', c.tag ? `@${c.tag}` : c.address]], 'Remove');
  if (tx) S.cwait.set(c.id, { gone: true });
  return tx;
}

// ------------------------------------------------------------------ Bezahlen an @name (tARC, tPEP: ein Schluessel ist auf beiden dieselbe Person)
export const isTag = (t) => /^@[a-z0-9_]{2,24}$/i.test(String(t || '').trim());
export const paysTags = (chain) => chain === NET || chain === 'test';
export const payTo = (chain, to) => get('payto', { chain, to: to.trim() });

// ------------------------------------------------------------------ Leute: Profil, Suche, Folgen (A:// auf ARCADE, wie arcade-v1 "People")
// Alles davon ist oeffentlich und steht auf der Chain. Entwuerfe und Gesuchtes bleiben in diesem Tab.
let F = null;        // {me: Profil, follows: {following, followers}}
let form = null;     // was gerade bearbeitet wird: {name, bio, url, picture}
let seen = '';       // wen die rechte Seite zeigt (Adresse), leer: das eigene Profil
const pics = new Map();
const pending = { follow: new Map(), profile: null };   // was auf den naechsten Block wartet; profile: die Fassung davor

const utf8 = (t) => new TextEncoder().encode(t);
/** Eintrag eines Bildes, wie die Chain ihn verlangt (arcade-v1 blob.rs): Baum aus Stuecken zu 127 Bytes, Laenge, Klasse "fuer immer", Typ */
export function pictureRecord(bytes, type) {
  const h = (tag, ...p) => C.sha256(C.concatBytes(Uint8Array.of(tag), ...p));
  const stack = [];
  for (let i = 0; i < bytes.length; i += 127) {
    const leaf = new Uint8Array(127); leaf.set(bytes.subarray(i, i + 127));
    let x = h(0, leaf), n = 0;
    while (stack.length && stack.at(-1)[0] === n) { x = h(1, stack.pop()[1], x); n++; }
    stack.push([n, x]);
  }
  let root = stack.pop()[1];
  while (stack.length) root = h(1, stack.pop()[1], root);
  const len = new Uint8Array(8); new DataView(len.buffer).setBigUint64(0, BigInt(bytes.length), true);
  return record(`${hexOf('ablb')}${C.bytesToHex(root)}${C.bytesToHex(len)}0000${hexOf(type)}`);
}
const typeOf = (b) => (b[0] === 0x89 && b[1] === 0x50 ? 'image/png' : b[0] === 0xff && b[1] === 0xd8 ? 'image/jpeg'
  : b[0] === 0x52 && b[1] === 0x49 && b[8] === 0x57 && b[9] === 0x45 ? 'image/webp' : b[0] === 0x47 && b[1] === 0x49 ? 'image/gif' : '');
// die Seite erlaubt Bilder nur von sich selbst und als data: (CSP), nicht als blob:
const dataUrl = (b, t) => new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result); r.onerror = no; r.readAsDataURL(new Blob([b], { type: t })); });
/** Bild eines Profils aus der Chain, sonst der Anfangsbuchstabe. Gezeigt wird nur, was wirklich ein Bild ist */
function face(p, big) {
  const id = p?.profile?.p || '', name = (p?.profile?.n || p?.tag || '?').replace(/^@/, '');
  return `<span class="face${big ? ' big' : ''}" ${/^[0-9a-f]{64}$/.test(id) ? `data-pic="${id}"` : ''} aria-hidden="true">${esc([...name][0]?.toUpperCase() || '?')}</span>`;
}
function faces(root) {
  root.querySelectorAll('.face[data-pic]').forEach(async (el) => {
    const id = el.dataset.pic;
    if (!pics.has(id)) {
      pics.set(id, fetch(`/r/git/blob/${id}`).then(async (r) => {
        if (!r.ok) throw new Error('no picture');
        const b = new Uint8Array(await r.arrayBuffer()), t = typeOf(b);
        if (!t || b.length > 2000000) throw new Error('no picture');
        return dataUrl(b, t);
      }));
      pics.get(id).catch(() => pics.delete(id));
    }
    try { const src = await pics.get(id), img = new Image(); img.src = src; img.alt = ''; await img.decode(); el.replaceChildren(img); } catch { /* Buchstabe bleibt */ }
  });
}
const nameOf = (p) => p?.profile?.n || (p?.tag ? `@${p.tag}` : `${String(p?.address || '').slice(0, 12)}…`);
const link = (u) => (/^https:\/\/[^\s"'<>]+$/.test(u || '') ? `<a href="${esc(u)}" target="_blank" rel="noopener noreferrer nofollow">${esc(u)}</a>` : esc(u || ''));
const fresh2 = (v) => ({ name: v?.n || '', bio: v?.b || '', url: v?.u || '', picture: v?.p || '' });

export async function people() {
  X.layout('people', ['My profile', 'People', 'Card'], 'M');
  const { P } = X;
  P.L.innerHTML = '<div class="box" id="pform"><h2>My profile</h2><p class="muted">Loading …</p></div>';
  P.M.innerHTML = `<div class="box"><h2>Find people <span class="hx">${NAME}</span></h2><input id="pq" type="search" maxlength="60" autocapitalize="none" spellcheck="false" placeholder="Name or @name" aria-label="Search people"><div id="phits"></div></div>
    <div class="box" id="pbook"><h2>Address book</h2><p class="muted">Loading …</p></div><div class="box" id="pfol"><h2>Following</h2><p class="muted">Loading …</p></div><div class="box" id="pfan"><h2>Followers</h2><p class="muted">Loading …</p></div>`;
  P.R.innerHTML = '<div class="box" id="pcard"><h2>Card</h2><p class="muted">Loading …</p></div><div class="box hidden" id="cbook"></div>';
  let t = null;
  $('#pq').oninput = () => { clearTimeout(t); t = setTimeout(hits, 350); };
  if (F) drawPeople();   // sofort der letzte Stand, das Neue kommt still dazu (E19)
  await loadPeople();
}
async function loadPeople() {
  let f;
  try { const [mine, follows] = await Promise.all([get('profile'), get('follows'), poll()]); f = { me: mine, follows }; } catch (e) {
    if (!F && $('#pform')) put($('#pform'), `<h2>My profile</h2><p class="msg wait">${esc(e.message)}</p>`);
    return;
  }
  // ein @name, den heute niemand haelt, hat keine Adresse: dann steht er selbst fuer den Eintrag
  f.follows.following.forEach((p) => { p.address ||= `@${p.tag}`; });
  F = f;
  // was der Block inzwischen zeigt, ist nicht mehr unterwegs
  for (const [k, on] of pending.follow) if (F.follows.following.some((p) => p.address === k) === on) pending.follow.delete(k);
  if (pending.profile != null && F.me.versions > pending.profile) pending.profile = null;
  drawPeople();
}
function drawPeople() {
  if (!$('#pform')) return;
  if (!inUse($('#pform'))) drawForm();
  drawBook(); drawLists(); showCard(seen);
  X.stats([['Following', String(F.follows.following.length), ''], ['Followers', String(F.follows.followers.length), ''], ['Profile', F.me.height != null ? 'published' : 'none', '']]);
}

function drawForm() {
  const el = $('#pform'), can = rich();
  if (!el) return;
  form ??= fresh2(F.me.profile);
  const head = F.me.height != null ? `<span class="hx">version ${F.me.versions}</span>` : '';
  if (!put(el, `<h2>My profile ${head}</h2>
    <div class="facerow">${face({ profile: { n: form.name, p: form.picture }, tag: arc().tag }, true)}<span><button type="button" class="alt sm" id="ppic" ${can ? '' : 'disabled'}>Choose picture</button>${form.picture ? ' <button type="button" class="link" id="pnop">Remove</button>' : ''}
      <input type="file" id="pfile" accept="image/png,image/jpeg,image/webp" class="hidden"><span class="muted small"><br>Cut to a square and made small; kept on the chain for good.</span></span></div>
    <label for="pn">Display name</label><input id="pn" maxlength="64" value="${esc(form.name)}" placeholder="How people see you">
    <label for="pb">About</label><textarea id="pb" rows="4" maxlength="400" placeholder="A few words about you">${esc(form.bio)}</textarea>
    <label for="pu">Link</label><input id="pu" maxlength="200" inputmode="url" autocapitalize="none" spellcheck="false" value="${esc(form.url)}" placeholder="https://…">
    <div class="row"><button type="button" id="ppub" ${can ? '' : 'disabled'}>${F.me.height != null ? 'Publish changes' : 'Publish profile'}</button></div>
    ${pending.profile != null ? '<p class="wait small note">Your profile is on its way – it shows with the next block.</p>' : ''}
    <p class="muted small">Public on the ${NAME} chain: everyone in the Arcade network can read it, and older versions stay readable.${can ? '' : ` ${esc(why(`Publishing needs some ${UNIT} for the fee (Wallet → First steps).`))}`}</p>`)) return;
  for (const [i, k] of [['pn', 'name'], ['pb', 'bio'], ['pu', 'url']]) $(`#${i}`).oninput = () => { form[k] = $(`#${i}`).value; };
  $('#ppic').onclick = () => $('#pfile').click();
  if ($('#pnop')) $('#pnop').onclick = () => { form.picture = ''; drawForm(); };
  $('#pfile').onchange = () => { const f = $('#pfile').files[0]; if (f) run(el, (box) => newPicture(box, f)); };
  $('#ppub').onclick = () => run(el, publish);
  faces(el);
}
async function newPicture(box, file) {
  X.msg(box, 'Making it small …', 'wait');
  let bmp;
  try { bmp = await createImageBitmap(file); } catch { throw new Error('This file is not a picture the browser can read.'); }
  const n = Math.min(bmp.width, bmp.height), cv = document.createElement('canvas'); cv.width = cv.height = 256;
  cv.getContext('2d').drawImage(bmp, (bmp.width - n) / 2, (bmp.height - n) / 2, n, n, 0, 0, 256, 256);
  let bytes = null;
  for (const q of [0.85, 0.7, 0.5]) {
    const b = await new Promise((ok) => cv.toBlob(ok, 'image/webp', q));
    bytes = new Uint8Array(await b.arrayBuffer());
    if (bytes.length <= 30000) break;
  }
  if (bytes.length > 60000) throw new Error('This picture stays too large even when made small. Please take another.');
  const want = pictureRecord(bytes, typeOf(bytes)), b64 = btoa(Array.from(bytes, (x) => String.fromCharCode(x)).join(''));
  // 0.01 tARC je angefangenem kB kostet das Bild selbst, dazu die Netzgebuehr des Eintrags
  const got = await write(box, 'picture', { b64 }, (s) => s === want, 'Put this picture on the chain?', [['Size', `${(bytes.length / 1000).toFixed(1)} kB`], ['Kept', 'for good, public']], 'Publish picture',
    { send: 'picture', extra: Math.ceil(bytes.length / 1000) * 1000000 });
  if (!got) return;
  pics.set(got.blob, Promise.resolve(`data:${typeOf(bytes)};base64,${b64}`));
  form.picture = got.blob;
  drawForm();
  X.toast('Picture sent. Now publish your profile so that it shows.');
}
async function publish(box) {
  const v = { name: form.name.trim(), bio: form.bio.trim(), url: form.url.trim(), picture: form.picture };
  if (!v.name && !v.bio && !v.url && !v.picture) return X.msg(box, 'Please fill in something first.');
  if (v.url && !/^https:\/\/\S+$/.test(v.url)) return X.msg(box, 'The link must start with https://');
  // A:// Version 1, Art 1: JSON mit den Feldern in dieser Reihenfolge
  const o = {};
  if (v.bio) o.b = v.bio; if (v.name) o.n = v.name; if (v.picture) o.p = v.picture; if (v.url) o.u = v.url;
  const body = JSON.stringify(o);
  if (utf8(body).length > 900) return X.msg(box, 'That is too long for one entry on the chain – please shorten the text.');
  const want = record(`${DATA}${hexOf('A://')}11${hexOf(body)}`);
  if (!await write(box, 'profile', v, (s) => s === want, 'Publish your profile?', [['Name', v.name || '–'], ['About', v.bio.length > 80 ? `${v.bio.slice(0, 80)}…` : v.bio || '–'], ['Link', v.url || '–'], ['Picture', v.picture ? 'yes' : 'none']], 'Publish')) return;
  pending.profile = F.me.versions || 0;
  drawForm();
  X.toast('Sent – your profile shows with the next block.');
}

const following = (a) => (pending.follow.has(a) ? pending.follow.get(a) : F.follows.following.some((p) => p.address === a));
function row(p) {
  const on = following(p.address), self = p.address === arc().address;
  return `<div class="li prow">${face(p)}<button type="button" class="link pwho" data-a="${esc(p.address)}"><b>${esc(nameOf(p))}</b><span class="muted small">${p.tag ? `@${esc(p.tag)}` : esc(p.address)}</span></button>
    ${self ? '<span class="tag">you</span>' : pending.follow.has(p.address) ? '<span class="tag wait">next block</span>' : `<button type="button" class="alt sm pfb" data-a="${esc(p.address)}" ${rich() && (on || p.tag) ? '' : `disabled title="${esc(p.tag || on ? why() : 'Only people with an @name can be followed')}"`}>${on ? 'Unfollow' : 'Follow'}</button>`}</div>`;
}
const known = new Map();   // zuletzt gezeigte Leute, Adresse -> Eintrag
function fill(el, title, list, none) {
  list.forEach((p) => known.set(p.address, { ...known.get(p.address), ...p }));
  if (!el || el.querySelector('.ask') || !put(el, `${title}${list.length ? `<div class="list">${list.map(row).join('')}</div>` : `<p class="muted">${none}</p>`}`)) return;
  el.querySelectorAll('.pwho').forEach((b) => { b.onclick = () => { showCard(b.dataset.a); X.showPanel('R'); }; });
  el.querySelectorAll('.pfb').forEach((b) => { b.onclick = () => run(el.closest('.box'), (box) => follow(box, known.get(b.dataset.a))); });
  faces(el);
}
function drawBook() {
  const el = $('#pbook'), l = contactRows();
  if (!el || !put(el, `<h2>Address book <span class="hx">${l.length}</span></h2>${l.length ? `<div class="list">${l.map((c) => `<div class="li prow">${face({ profile: { n: c.name } })}<button type="button" class="link pwho" data-a="${esc(c.address || `@${c.tag}`)}"><b>${esc(c.name)}</b><span class="muted small">${[c.tag && `@${esc(c.tag)}`, c.note && esc(c.note.length > 60 ? `${c.note.slice(0, 60)}…` : c.note)].filter(Boolean).join(' · ') || esc(c.address)}</span></button>${c.wait ? '<span class="tag wait">next block</span>' : ''}</div>`).join('')}</div>`
    : '<p class="muted">Empty. Open someone’s card and add them. Your address book is encrypted on the chain – only you can read it.</p>'}`)) return;
  el.querySelectorAll('.pwho').forEach((b) => { b.onclick = () => { showCard(b.dataset.a); X.showPanel('R'); }; });
}
/** Auf der Karte: im Adressbuch oder nicht, aendern, entfernen */
function bookPart(p, edit = false) {
  const el = $('#cbook'), c = contactOf(p.address, p.tag), can = rich();
  if (!el) return;
  if (edit) {
    el.innerHTML = `<h2>${c ? 'Change contact' : 'Add to address book'}</h2><label for="cbn">Name</label><input id="cbn" maxlength="60" value="${esc(c?.name || nameOf(p))}"><label for="cbt">Note</label><textarea id="cbt" rows="2" maxlength="400" placeholder="Only you can read this">${esc(c?.note || '')}</textarea>
      <div class="row"><button type="button" id="cbs">Save</button><button type="button" class="alt" id="cbx">Cancel</button></div>`;
    $('#cbx').onclick = () => bookPart(p);
    $('#cbs').onclick = () => run(el, async (box) => {
      if (!await contactSave(box, { id: c?.id, raw: c?.raw, name: $('#cbn').value, note: $('#cbt').value, tag: p.tag, address: p.address })) return;
      X.toast('Saved – final with the next block.'); drawBook(); bookPart(p);
    });
    $('#cbn').focus();
    return;
  }
  el.innerHTML = c ? `<h2>In your address book${c.wait ? ' <span class="tag wait">next block</span>' : ''}</h2><p><b>${esc(c.name)}</b></p>${c.note ? `<p class="pbio">${esc(c.note)}</p>` : ''}
      <div class="row"><button type="button" class="alt sm" id="cbe" ${can && !c.wait ? '' : 'disabled'}>Change</button><button type="button" class="alt sm" id="cbd" ${can && !c.wait ? '' : 'disabled'}>Remove</button></div>`
    : `<div class="row"><button type="button" class="alt" id="cbe" ${can ? '' : 'disabled'}>Add to address book</button></div>`;
  $('#cbe').onclick = () => bookPart(p, true);
  if ($('#cbd')) $('#cbd').onclick = () => run(el, async (box) => { if (await contactDrop(box, c)) { X.toast('Removed – final with the next block.'); drawBook(); bookPart(p); } });
}
function drawLists() {
  const { following: a, followers: b } = F.follows;
  fill($('#pfol'), `<h2>Following <span class="hx">${a.length}</span></h2>`, a, 'Nobody yet. Find people above and follow them.');
  fill($('#pfan'), `<h2>Followers <span class="hx">${b.length}</span></h2>`, b, 'Nobody yet.');
}
let found = [];         // was die Suche gerade zeigt
const drawHits = (q) => fill($('#phits'), '', found, `Nobody found for “${esc(q)}”.`);
async function hits() {
  const q = $('#pq')?.value.trim(), el = $('#phits');
  if (!el) return;
  if (!q) { found = []; put(el, ''); return; }
  let r;
  try { r = (await get('search', { q })).results || []; } catch (e) { if ($('#pq')?.value.trim() === q) put(el, `<p class="msg wait small">${esc(e.message)}</p>`); return; }
  if ($('#pq')?.value.trim() === q) { found = r; drawHits(q); }
}
async function follow(box, p) {
  const on = !following(p.address), was = F.follows.following.find((x) => x.address === p.address);
  // gefolgt wird dem @namen; abbestellt wird, was der Eintrag damals nannte
  const tag = String((on ? p.tag : was?.follow_key || p.tag) || '').replace(/^@/, '');
  if (!tag) throw new Error('Only people with an @name can be followed.');
  const start = `${DATA}${hexOf('A://')}${on ? '12' : '13'}`;
  const want = record(`${start}${hexOf(tag)}`);
  if (!await write(box, 'follow', { tag, on }, (s) => s === want, `${on ? 'Follow' : 'Unfollow'} ${nameOf(p)}?`, [['Who', p.tag ? `@${p.tag}` : p.address], ['Visible', 'public, everyone can see it']], on ? 'Follow' : 'Unfollow')) return;
  pending.follow.set(p.address, on);
  X.toast(`${on ? 'Following' : 'Unfollowed'} ${nameOf(p)} – counts with the next block.`);
  drawLists(); showCard(seen);
  if ($('#pq')?.value.trim() && found.length) drawHits('');
}
async function showCard(a) {
  const el = $('#pcard');
  if (!el) return;
  const other = seen !== (a || '');
  if (other) $('#cbook')?.replaceChildren();
  seen = a || '';
  let p = F.me;
  if (seen && seen !== arc().address) {
    // wer angetippt wurde, steht sofort da; Zahlen und Text folgen
    const k = known.get(seen), blank = other || !el._html;
    if (blank) put(el, `<h2>Card</h2>${k ? `<div class="facerow">${face(k, true)}<span><b class="name small-name">${esc(nameOf(k))}</b><br><span class="muted">${k.tag ? `@${esc(k.tag)}` : 'no @name'}</span></span></div>` : ''}<p class="muted">Loading …</p>`);
    try { p = await get('profile', { who: seen }); } catch (e) { if (seen === a && el.isConnected && blank) put(el, `<h2>Card</h2><p class="msg wait">${esc(e.message)}</p>`); return; }
    if (seen !== a || !el.isConnected) return;
    known.set(p.address, { ...known.get(p.address), ...p });
  }
  const v = p.profile || {}, self = p.address === arc().address;
  $('#cbook').classList.toggle('hidden', self);
  // wer hier gerade etwas eintraegt oder gefragt wird, behaelt es
  if (!self && !$('#cbn') && !inUse($('#cbook'))) bookPart(p);
  if (el.querySelector('.ask') || !put(el, `<h2>${self ? 'How others see you' : 'Card'}</h2><div class="facerow">${face(p, true)}<span><b class="name small-name">${esc(nameOf(p))}</b><br><span class="muted">${p.tag ? `@${esc(p.tag)}` : 'no @name'}</span></span></div>
    ${v.b ? `<p class="pbio">${esc(v.b)}</p>` : p.height == null ? '<p class="muted">No profile published yet.</p>' : ''}${v.u ? `<p class="brk">${link(v.u)}</p>` : ''}
    <div class="kv"><b>Followers</b><span>${p.followers ?? 0}</span><b>Following</b><span>${p.following ?? 0}</span><b>Address</b><span class="mono small brk">${esc(p.address)}</span>${p.height != null ? `<b>Published</b><span>block ${p.height.toLocaleString('en-US')}</span>` : ''}</div>
    ${self ? '' : `<div class="row">${row(p).includes('pfb') ? `<button type="button" id="cfol" ${rich() && (following(p.address) || p.tag) ? '' : 'disabled'}>${following(p.address) ? 'Unfollow' : 'Follow'}</button>` : ''}<button type="button" class="alt" id="cmsg">Message</button><button type="button" class="alt" id="cpay">Send ${UNIT}</button></div>`}`)) return;
  faces(el);
  if ($('#cfol')) $('#cfol').onclick = () => run(el, (box) => follow(box, p));
  const to = p.tag ? `@${p.tag}` : p.address;
  if ($('#cmsg')) $('#cmsg').onclick = () => writeTo(p, to);
  if ($('#cpay')) $('#cpay').onclick = () => X.pay(to);
}
/** Von aussen (Activity, Senden): das Gespraech mit diesem @name oder dieser Adresse oeffnen; `said` steht schon im Schreibfeld */
export function talkTo(to, said = '') {
  const k = find(to);
  if (!k) return false;
  writeTo(k, k.tag ? `@${k.tag}` : k.address);
  if (said) talks.set(talk(), said);
  return true;
}
/** Dieser Person schreiben: das Gespraech mit ihr, wenn es schon eines gibt, sonst ein neues; auch am Handy gleich im Chat (E20) */
function writeTo(p, to) {
  const k = S.keys.find((x) => x.address === p.address) || (p.tag && S.keys.find((x) => x.tag === p.tag));
  makeGroup = false;
  composeNew = !(k && all().some((r) => r.peer === k.pubkey));
  conv = composeNew ? null : k.pubkey;
  if (composeNew) draft.to = to;
  panel = 'M';
  location.hash = 'msgs';
}
