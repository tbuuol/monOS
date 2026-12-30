// Die Arcade-Ebene der Nutzer-Seite (Plan v1-apps-ledger Schritt 6, Nutzer 2026-12-23): wer beim Anmelden "Arcade" waehlt,
// hat seinen @name auf der ARCADE-Chain (tARC), das Wallet beginnt dort, und der Messenger ist der von arcade-v1.
// Diese Datei wird nur in dieser Ebene geladen; die Kotia-Ebene (app.js) bleibt, wie sie ist.
//
// Die Box gibt jedem dieselben verschluesselten Nachrichten und dieselbe Schluesselliste (/api/arc/msgs); welche fuer uns
// sind und an wen wir schreiben, weiss nur dieser Tab. Gesendetes steht als eigene Kopie auf der Chain, an den eigenen
// Schluessel (wie arcade-v1). Gespeichert wird nichts, weder hier noch auf der Box.
import * as C from './crypto.js?v=18';
import * as W from './wallet.js?v=19';
import * as M from './arcmsg.js?v=4';
import * as G from './arcgroups.js?v=4';
import * as K from './kit.js?v=6';
import * as T from './talk.js?v=2';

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
export const rich = () => { const m = arc(); return m.confirmed + m.unconfirmed > 0 || (m.error ? null : false); };
/** Warum ein Knopf gesperrt ist: '' (ist er nicht), der Knoten schweigt, oder `need` */
const why = (need = `You need some ${UNIT} first.`) => (rich() ? '' : rich() === null ? `The ${NAME} node is ${arc().late == null ? 'not answering right now' : 'still starting'}. Your coins are safe.` : need);

/** Der Stand auf der ARCADE-Chain: {address, tag, claiming, confirmed, unconfirmed, msgkey, height, late}. `late`: der Knoten der Arcade
 *  startet noch, Name, Nachrichten und Leute sind so lange die von diesem Block (K6). Das steht dann oben in den Meldungen */
export async function load() {
  const a = await get('me');
  X.note?.live('arc-late', a.late == null ? null : { kind: 'wait', text: `The ${NAME} node is still starting: you see everything up to block ${a.late.toLocaleString('en-US')}.`, foot: 'Sending works again in a few minutes.' });
  return a;
}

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
/** Ein Eintrag ins Orderbuch der Swaps (swap.js): `ask(rate)` laesst ihn bauen, `data` ist sein Inhalt (hex), den der Browser selbst gerechnet hat:
 *  unterschrieben wird nur genau dieser. -> txid oder null (abgebrochen) */
export async function entry(box, ask, data, { what, lines = [], yes = 'Send', warn = '', fee = {}, confirm = true, log = null }) {
  const k = await key(), want = record(DATA + data);
  await K.feeFor(NET, fee);
  let offer, s;
  for (let ok = 'again'; ok === 'again';) {
    X.msg(box, 'Building the transaction …', 'wait');
    offer = await ask(fee.rate);
    X.msg(box, '', 'muted');
    s = sign(offer, k, (x) => x === want, fee.rate);
    ok = !confirm || await K.askFee(fee, (f) => X.confirmCard(box, what, [...lines, ['Fee', `${pep(s.fee)} ${UNIT}`]], yes, { chain: NET, fee: f, warn }));
    if (!ok) return null;
  }
  X.msg(box, 'Sending …', 'wait');
  const sent = await sendTx(box, { offer: offer.offer, hex: s.hex }, 'send', log ? { n: 0, kind: 'swap', fee: s.fee, ...log } : false);
  X.msg(box, '', 'muted');
  return sent.txid;
}
/** Was ein solcher Eintrag kostet, der einen Coin ausgibt (wie die Box ihn rechnet) */
export const entryFee = (data, rate) => Math.ceil(sizeOf({ inputs: [0], outputs: [{ script: record(DATA + data) }, { script: '00'.repeat(25) }] }) * rate);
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
    <p class="msg muted small" id="atm" aria-live="polite">2–24 of a–z, 0–9 and _</p>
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
  const has = rich(), f = X.faucet(), asked = !!f && !f.off && f.asked && f.wait_until > f.now, free = !!f && !f.off && !asked;
  // die anderen Arcades fuellen neue Adressen auf (Nutzer 2026-12-30); zugesagt ist das nie, darum bleibt der Weg ueber einen Menschen
  const person = '<button type="button" class="link" data-how="ask">Copy a message to a friend</button> <button type="button" class="link" data-how="copy">Copy only my address</button>';
  const steps = [
    { done: has, t: `Get ${UNIT}`, how: free ? 'faucet' : 'ask', btn: free ? `Ask for ${UNIT}` : 'Copy message', and: free ? person : '<button type="button" class="link" data-how="copy">Copy only my address</button>',
      note: `Testnet coins without value. ${free ? 'Another arcade gives new people their first ones, if it has some to spare. Someone you know can send you some too:'
        : `${asked ? `${X.faucetWaits(f)} ` : ''}Someone who already has some can send you a little too: “Copy message” gives you a ready sentence with your address to pass on.`}` },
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
      else if (b.dataset.how === 'faucet') X.askCoins(el.querySelector('.box'), b);
      else if (b.dataset.how === 'ask') X.copy(`Hi! I am new in the Arcade network. Could you send a little ${UNIT} (testnet coins without value) to my address ${a.address}? Thank you!`, b);
      else if (b.dataset.how === 'claim') { X.showPanel('L'); $('#atn')?.focus(); }
      else if (b.dataset.how === 'msgs') T.openCard('');   // der Knopf dazu steht rechts (E20)
      else location.hash = b.dataset.how;
    };
  });
}

// ------------------------------------------------------------------ Messenger (arcade-v1): was talk.js von dieser Ebene braucht (`messenger`)
const fresh = () => ({ next: '', rev: '', keys: [], book: null, sent: [], first: true, rest: null, contacts: [], cwait: new Map() });
let S = fresh();           // alles nur in diesem Tab
let announced = false, polling = null;
let crew = new Map();      // neue Gruppe: wer dabei sein soll, Gespraech -> Name
export function reset() { X?.note?.live('arc-late', null); S = fresh(); announced = false; crew.clear(); dues = null; F = null; form = null; seen = null; asked.clear(); pending.follow.clear(); pending.profile = null; known.clear(); found = []; }

const mk = () => X.acct().msg;   // {secret, pubkey}: aus den 12 Woertern, wie arcade-v1
const keyOn = () => !!arc().msgkey && arc().msgkey.pubkey === mk().pubkey;
/** Wer hinter einem Schluessel steht. Nennen mehrere Adressen denselben, gilt die, von der die Nachricht kam, sonst die aelteste */
function person(pub, from) {
  const all = S.keys.filter((k) => k.pubkey === pub);
  return all.find((k) => k.address === from) || all.sort((a, b) => a.height - b.height)[0] || null;
}
/** Ein Gespraech gehoert dem Schluessel des anderen; wer keinen hat, steht mit "p:" und seiner Adresse da: Karte ja, schreiben nein */
const bare = (peer) => (String(peer).startsWith('p:') ? { address: peer.slice(2), tag: '', ...known.get(peer.slice(2)) } : null);
const isGroup = (p) => String(p || '').startsWith('g:');
function label(pub, from) {
  if (pub === mk().pubkey) return 'Note to yourself';
  if (isGroup(pub)) return S.book?.find(pub.slice(2))?.name || 'Group';
  const p = bare(pub) || person(pub, from), c = p && contactOf(p.address, p.tag);
  if (c && c.name !== `@${p.tag}`) return p.tag ? `${c.name} (@${p.tag})` : c.name;
  return p?.tag ? `@${p.tag}` : p ? `${p.address.slice(0, 10)}…` : `unknown (${String(pub).slice(0, 8)})`;
}
/** Der kurze Name, fuer "pip: bin um acht da" */
const short = (pub, from) => { const p = person(pub, from); return pub === mk().pubkey ? 'You' : (p && contactOf(p.address, p.tag)?.name) || (p?.tag ? `@${p.tag}` : label(pub, from)); };
/** Die Person hinter einem Gespraech oder einer Zeile, fuer ihre Karte (person.js). `no`: warum man ihr nicht schreiben kann */
function who(peer, at) {
  if (!peer || isGroup(peer)) return null;
  const b = bare(peer), p = b || person(peer, at), self = peer === mk().pubkey || p?.address === arc().address, name = self ? 'You' : label(peer, at);
  return { address: p?.address || at || '', tag: p?.tag || '', name: p?.tag ? `@${p.tag}` : '', key: b ? '' : peer, label: name, self,
    no: b ? `${name} has not turned on the messenger yet, so nobody can write to them.` : p ? '' : 'This sender has not published a messenger key, so there is no way to answer.' };
}
/** @name oder ARCADE-Adresse -> Eintrag der Schluesselliste; gesucht wird hier, die Box erfaehrt nicht, wer gemeint ist */
export function find(to) {
  const t = to.trim(), n = t.replace(/^@/, '').toLowerCase();
  return S.keys.find((k) => k.tag === n) || S.keys.find((k) => k.address === t) || null;
}
/** Jemand aus einer Liste {address, tag}, fuer die Karte. Ein @name, den heute niemand haelt, hat keine Adresse */
export function personOf(p) {
  if (p.address && !p.address.startsWith('@')) { if (!known.has(p.address)) known.set(p.address, { address: p.address, tag: p.tag || '' }); return who(peerOf(p), p.address); }
  const n = `@${String(p.tag || p.address || '').replace(/^@/, '')}`;
  return { address: '', tag: '', name: '', key: '', self: false, label: n, no: `Nobody has the name ${n} right now.` };
}
/** Das Gespraech mit dieser Person {address, tag} */
const peerOf = (p) => (S.keys.find((x) => x.address === p.address) || (p.tag && S.keys.find((x) => x.tag === p.tag)))?.pubkey || `p:${p.address}`;
const text = (t) => (/^\u0000?arcade-group/.test(t || '') ? 'A group message this page cannot read.' : String(t || '').replace(/[\u0000-\u0008\u000b-\u001f]/g, ''));
const called = (m) => (m.tag ? `@${m.tag}` : `${String(m.address).slice(0, 10)}…`);
export const groupLine = (l) => (l.kind === 'left' ? 'left the group' : l.kind === 'update' ? 'changed the group’s details' : text(l.text));
/** Alles, das Neueste zuerst. Eine Gruppe beginnt mit der Einladung; was davor geschrieben wurde (`old`), ist fuer uns nicht neu */
function rows() {
  const mails = S.book?.mails() || [], have = new Set(mails.map((x) => x.id)), me = mk().pubkey;
  return [
    ...mails.map((x) => { const own = x.sender === me; return { in: !own, id: x.id, peer: own ? x.to || me : x.sender, at: own ? x.toAddress : x.from, text: text(x.text), file: x.file, h: x.h, t: x.t }; }),
    ...S.sent.filter((x) => !have.has(x.id)).map((x) => ({ in: false, id: x.id, peer: x.peer, at: x.at, text: text(x.text), h: Infinity, t: x.t })),
    ...groups().flatMap((g) => { const peer = `g:${g.root}`, by = g.by; return [{ in: by.key !== me, id: peer, peer, who: by.key, at: by.from, kind: 'invite', text: by.key === me ? 'created this group' : 'added you to this group', h: by.h, t: by.t },
      ...S.book.lines(g.root).map((l) => ({ in: l.from !== arc().address, id: l.id, peer, who: l.sender, at: l.from, kind: l.kind, text: l.kind === 'added' ? `added ${l.added.map(called).join(', ')}` : groupLine(l), file: l.file, h: l.h, t: l.t, old: l.h < by.h }))]; }),
  ].map((x, n) => ({ ...x, n })).sort((a, b) => (a.h === b.h ? b.n - a.n : b.h - a.h));
}

/** Neue Nachrichten holen und probieren; nie zweimal zugleich */
export function poll() { return (polling ??= fetchNew().finally(() => { polling = null; })); }
async function fetchNew() {
  const s = S;
  s.book ??= G.book(mk(), arc().address);
  if (s.first || s.cwait.size) await loadContacts().catch(() => {});
  // kam das erste Lesen, als der Knoten noch startete, fehlen die Zeiten und das Neueste: ist er da, einmal alles frisch (K6)
  const again = !!s.late && arc().late == null, to = again ? { book: G.book(mk(), arc().address), next: '' } : s;
  let r;
  do {
    r = await get('msgs', { after: to.next, rev: s.rev });
    if (s !== S) return;   // inzwischen abgemeldet
    if (r.keys) { s.keys = r.keys; s.rev = r.rev; }
    to.book.add(r.items);
    to.next = r.next;
  } while (r.more);
  if (s.first || again) Object.assign(s, to, { late: !!r.late });
  await waits(s);
  if (s === S) s.first = false;
}
/** Was im Mempool wartet (Nutzer 2026-12-24): die Box gibt jedem dieselbe Liste. Ohne Antwort bleibt alles, wie es ist */
async function waits(s) {
  let r;
  try { r = await get('waiting'); } catch { return {}; }
  return s === S ? s.book.waiting(r.items) : {};
}
/** Nur das Wartende; ist etwas davon weg, gleich nach dem Block sehen. -> true, wenn sich etwas geaendert hat */
async function quick() {
  if (polling || S.first || !S.book) return false;
  const w = await waits(S);
  if (w.gone) await poll().catch(() => {});
  return !!(w.gone || w.changed || w.fresh?.length);
}
/** Vom Takt der Seite: Leute nachziehen, was ein neuer Block bringt; nie, waehrend jemand tippt */
export function tick() {
  if ($('#pform') && (!F || pending.profile != null || pending.follow.size || S.cwait.size) && !X.P.L.contains(document.activeElement) && !X.P.R.contains(document.activeElement)) loadPeople();
}

const NOT_FOUND = 'is not in the messenger: no such name, or it is not turned on there';
/** Leute (und Gruppen) aus dem, was der Browser schon hat: Adressbuch, Gespraeche, alle mit Messenger */
function seek(q) {
  const out = new Map(), add = (p, sub, name) => { const peer = peerOf(p); if (!out.has(peer) && peer !== mk().pubkey) out.set(peer, { peer, address: p.address, name, full: p.tag ? `@${p.tag}` : '', sub }); };
  const has = (...l) => l.some((t) => t && t.toLowerCase().includes(q));
  for (const c of contactRows()) if (has(c.name, c.tag) && (c.address || c.tag)) { if (!known.has(c.address)) known.set(c.address, { address: c.address, tag: c.tag }); add(c, [c.tag && `@${c.tag}`, 'in your address book'].filter(Boolean).join(' · '), c.name); }
  for (const p of new Set(rows().map((r) => r.peer))) {
    if (isGroup(p)) { const g = S.book.find(p.slice(2)); if (g && has(g.name)) out.set(p, { peer: p, name: g.name, sub: 'group' }); continue; }
    const x = person(p);
    if (x && has(x.tag)) add(x, 'you have written before', label(p));
  }
  for (const k of S.keys.filter((x) => has(x.tag)).sort((a, b) => b.tag.startsWith(q) - a.tag.startsWith(q) || a.tag.localeCompare(b.tag))) add(k, 'in the Arcade network', `@${k.tag}`);
  return [...out.values()];
}
/** Ein ganzer Name, den die Liste nicht kennt: gibt es die Person, laesst sich wenigstens ihre Karte zeigen */
async function full(q) {
  const k = find(q);
  if (k) return { peer: k.pubkey };
  let p = null;
  try { p = await get('profile', { who: q }); } catch { /* niemand */ }
  if (!p?.address) return { why: `${q} ${NOT_FOUND}.` };
  known.set(p.address, { ...known.get(p.address), ...p });
  return { peer: `p:${p.address}` };
}

const PARTS = 10;   // mehr Eintraege je Fassung sendet auch arcade-v1 nicht
const tooLong = () => new Error('The message is too long – please split it.');
/** Eine Nachricht versiegeln: fuer den anderen und als eigene Kopie */
function sealed(p, body) {
  const me = mk(), self = p.pubkey === me.pubkey, theirs = M.sealTo(me, p.pubkey, M.plain(body)), copy = self ? [] : M.sealTo(me, me.pubkey, M.copyBody(body, p.pubkey, p.address));
  if (theirs.length > PARTS || copy.length > PARTS) throw tooLong();
  return { self, theirs, copy, list: [...theirs, ...copy] };
}
// Der eigene Schluessel: ohne ihn kann niemand antworten. Wer noch keinen hat, schaltet ihn mit seiner ersten Nachricht ein, in derselben Karte (E21)
const off = () => !keyOn() && !announced;
const TURNS_ON = { text: 'This also turns on your messenger, so that people can write back.' };
/** "arcm" 01 03 Schluessel 01 eigene Adresse: damit faengt der Eintrag an, dahinter steht das Profil */
const keyRecord = (k) => { const start = `${DATA}${hexOf('arcm')}0103${mk().pubkey}01${C.bytesToHex(k.h160)}`; return (s) => s.startsWith('6a') && [4, 6, 8].includes(s.indexOf(start)); };
let dues = null;   // {rate, fee}: was das Einschalten zu diesem Satz kostet
async function dueFor(rate) {
  if (dues?.rate !== rate) { const k = await key(), o = await post('announce', { pubkey: mk().pubkey, rate }); dues = { rate, fee: sign(o, k, keyRecord(k), rate).fee }; }
  return dues.fee;
}
async function turnOn(box, k, rate) {
  X.msg(box, 'Turning on your messenger …', 'wait');
  const o = await post('announce', { pubkey: mk().pubkey, rate });
  await sendTx(box, { offer: o.offer, hex: sign(o, k, keyRecord(k), rate).hex });
  announced = true;
}
async function quote(peer, body, rate) {
  const list = isGroup(peer) ? S.book.say(group(peer.slice(2)), body).payloads : sealed(person(peer) || {}, body).list;
  const q = await post('quote', { payloads: list, rate });
  return { fee: q.fee + (off() ? await dueFor(rate) : 0), about: list.length > 1 || off() };
}
/** -> true, wenn es hinausging. Gefragt wird, wenn talk.js es will, der Text nicht in einen Eintrag passt oder der Messenger mit angeht */
async function send(box, peer, body, { fee, ask }) {
  if (isGroup(peer)) return !!await groupSay(box, group(peer.slice(2)), body, { fee, ask });
  X.msg(box, 'Encrypting …', 'wait');
  await poll();   // den neuesten Schluessel nehmen
  const p = person(peer);
  if (!p) throw new Error('This sender has not published a messenger key, so there is no way to answer.');
  const { self, theirs, copy, list } = sealed(p, body), name = self ? 'yourself' : p.tag ? `@${p.tag}` : p.address, k = await key(), turn = !self && off();
  for (let ok = ask || turn || theirs.length > 1 || copy.length > 1 ? 'again' : true; ok === 'again';) {
    const q = await post('quote', { payloads: list, rate: fee.rate }), also = turn ? await dueFor(fee.rate) : 0;
    X.msg(box, '', 'muted');
    ok = await K.askFee(fee, (x) => X.confirmCard(box, `Send message to ${name}?`, [['Chain', `${NAME} (testnet)`], ['Length', `${[...body].length} characters`], ['Fee', `about ${pep(q.fee + also)} ${UNIT}`]], 'Send',
      { chain: NET, fee: x, more: turn ? TURNS_ON : null, details: [['Transactions', self ? String(list.length) : `${list.length + (turn ? 1 : 0)} (${theirs.length} for ${name}, ${copy.length} as your own copy${turn ? ', 1 for the messenger' : ''})`]] }));
    if (!ok) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return false; }
  }
  const ids = [], end = K.begin('Sending a message …');
  try {
    if (turn) await turnOn(box, k, fee.rate);
    for (const payload of list) {
      X.msg(box, list.length > 2 ? `Sending ${ids.length + 1} of ${list.length} …` : 'Sending …', 'wait');
      ids.push(await piece(box, payload, k, fee.rate));
    }
  } catch (e) {
    if (ids.length < theirs.length) throw new Error(ids.length ? `Only ${ids.length} of ${list.length} transactions went out, so ${name} cannot read the message. ${e.message}` : e.message);
    X.toast(`Sent to ${name}, but your own copy did not go out completely (${e.message}): only this tab shows the message.`, 'err');
  } finally { end(); }
  // v1 fuehrt Gesendetes unter der ersten Transaktion der eigenen Kopie
  S.sent.push({ id: (self ? ids[0] : ids[theirs.length]) || ids[0], peer: p.pubkey, at: p.address, text: body, t: Math.floor(Date.now() / 1000) });
  return true;
}

/** Rechts unten: der eigene Schluessel, einmal veroeffentlicht. `small`: ein Gespraech ist offen, dann nur, solange etwas fehlt */
function own(el, small = false) {
  const a = arc(), state = keyOn() ? 'on' : announced ? 'wait' : 'off', need = why(`You need some ${UNIT} for the fee first (Wallet → First steps).`);
  el.classList.toggle('hidden', small && state === 'on');
  if (el.querySelector('.ask')) return;
  if (!put(el, `<h2>Messenger</h2>${state === 'on' ? `<p class="msg ok">On – people write to ${a.tag ? `@${esc(a.tag)}` : 'your ARCADE address (claim an @name to be found by name)'}.</p>`
    : state === 'wait' ? '<p class="msg wait">Your key is on its way – with the next block people can write to you.</p>'
      : `${a.msgkey ? '<p class="msg wait">Another messenger key is published for your address. This page cannot read messages sealed to that one.</p>' : '<p class="muted">Nobody can write to you yet. It turns on with your first message, or here.</p>'}
        <div class="row"><button type="button" class="alt" id="ann" ${need ? 'disabled' : ''}>${a.msgkey ? 'Publish my key' : 'Turn on messenger'}</button></div>${need ? `<p class="wait small note">${K.way(need)}</p>` : ''}`}`)) return;
  if ($('#ann')) $('#ann').onclick = () => run(el, async (box) => {
    if (!await write(box, 'announce', { pubkey: mk().pubkey }, keyRecord(await key()), 'Turn on your messenger?', [['What happens', 'your messenger key is written to the chain once, so people can write to you']], 'Turn on')) return;
    announced = true;
    X.toast('Sent – from the next block on, people can write to you.');
    own(el, small);
  });
}

export const messenger = { id: 'a', chain: NET, unit: UNIT, hint: 'To write to someone, type their @name above.', poll, quick, ready: () => !S.first, rows, label, short, who, find: seek, full, quote, send, own,
  rooms: () => groups().map((g) => ({ peer: `g:${g.root}`, name: g.name, by: g.by, own: g.by.key === mk().pubkey })),
  name: (q) => (/^@[a-z0-9_]{2,24}$/i.test(q) ? q.toLowerCase() : /^[1-9A-HJ-NP-Za-km-z]{26,40}$/.test(q) && /\d/.test(q) ? q : ''),
  why: () => why(`To write you need some ${UNIT} for the fee (Wallet → First steps).`), knows: (address) => !!contactOf(address, S.keys.find((k) => k.address === address)?.tag),
  state: () => (keyOn() ? 'on' : announced ? 'soon' : 'off'), group: (el, peer) => groupPanel(el, S.book.find(peer.slice(2))), make: (el) => groupForm(el), pick: (peer) => invitee(peer), rest: () => restBox() };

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
/** Karte mit den Gesamtkosten, dann senden. -> txids oder null (abgebrochen). `ask` false: eine kurze Zeile in eine Gruppe, in der man schon schrieb (E11) */
async function transmit(box, task, title, lines, yes, { fee = {}, ask = true } = {}) {
  if (S.rest) throw new Error('Something from before has not gone out completely yet – please send the rest first (Messages).');
  X.msg(box, 'Encrypting …', 'wait');
  const k = await key(), n = task.payloads.length, parts = batches(task.payloads), blocks = parts.length, turn = off();
  await K.feeFor(NET, fee);
  let cost = 0;
  for (let ok = ask || turn || n > 1 ? 'again' : true; ok === 'again';) {
    let have = 0;
    cost = turn ? await dueFor(fee.rate) : 0;
    for (const b of parts) { const q = await post('quote', { payloads: b, rate: fee.rate }); cost += q.fee; have = q.have; }
    if (have < cost) throw new Error(`Not enough ${UNIT}: about ${pep(cost)} needed, ${pep(have)} there. Nothing was sent.`);
    X.msg(box, '', 'muted');
    ok = await K.askFee(fee, (f) => X.confirmCard(box, title, [['Chain', `${NAME} (testnet)`], ...lines, ...(blocks > 1 ? [['How', `${n} transactions, over about ${blocks} blocks`]] : []), ['Fee', `about ${pep(cost)} ${UNIT}`]], yes,
      { chain: NET, fee: f, more: turn ? TURNS_ON : null, details: [['Transactions', String(n + (turn ? 1 : 0))]] }));
    if (!ok) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return null; }
  }
  task.rate = fee.rate;
  if (turn) await turnOn(box, k, fee.rate);
  const ids = await push(box, task, []);
  return Object.assign(ids, { fee: cost });
}
function restBox() {
  const el = $('#rest'), r = S.rest;
  if (!el || el.querySelector('.msg.wait')) return;
  const left = r ? r.task.payloads.length - r.ids.length : 0;
  if (!put(el, r ? `<p class="note wait small">${left} transaction${left === 1 ? '' : 's'} for “${esc(r.task.g.name)}” did not go out.</p><div class="row tight"><button type="button" class="sm" id="restgo">Send the rest</button><button type="button" class="link" id="restno">Forget it</button></div>` : '') || !r) return;
  $('#restgo').onclick = () => run(el, async (box) => { await push(box, r.task, r.ids); el._html = null; restBox(); X.toast('Everything is out now.'); T.draw(); });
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
export async function groupCreate(box, name, who, about = '') {
  const list = members(who), task = S.book.create(name, list, about, arc().tag);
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
export const groupSay = (box, g, t, how) => {
  const task = S.book.say(g, t);
  if (task.payloads.length > PARTS) throw tooLong();
  return transmit(box, task, `Send to “${g.name}”?`, [['Text', t.length > 200 ? `${t.slice(0, 200)}…` : t], ['Members', String(g.members.length - g.left.size)]], 'Send', how);
};

/** Eine neue Gruppe: ein Feld, der Name. Leute aus Adressbuch und Gespraechen tippt man an, alle anderen findet das Suchfeld links */
function groupForm(el) {
  el._html = null;
  el.innerHTML = `<div id="gform"><label for="gn">Name of the group</label><input id="gn" maxlength="60">
    <h3>People</h3><div class="chips" id="gpick"></div><p class="muted small">Someone else? <button type="button" class="link" id="gfind">Search for them</button> and tap their name.</p>
    <details><summary>More</summary><label for="gd">Description</label><textarea id="gd" rows="2" maxlength="500"></textarea></details>
    <p class="muted small">Only the members can read what is written here. You can add people later, too.</p>
    <div class="row"><button type="button" id="gmk">Create group</button><button type="button" class="alt" id="gno">Cancel</button></div></div>`;
  picks();
  $('#gfind').onclick = () => { X.showPanel('L'); $('#cq').focus(); };
  $('#gn').onkeydown = (e) => { if (e.key === 'Enter') $('#gmk').click(); };
  $('#gno').onclick = () => { crew.clear(); T.made(''); };
  $('#gmk').onclick = () => run(el.closest('.box'), async (box) => {
    if (!$('#gn').value.trim()) { $('#gn').focus(); throw new Error('Please give the group a name.'); }
    const g = await groupCreate(box, $('#gn').value, [...crew.keys()].map((p) => person(p)?.address), $('#gd').value);
    if (!g) return;
    crew.clear();
    X.toast(`“${g.name}” is on its way – the others see it with the next block.`);
    T.made(`g:${g.root}`);
  });
}
/** Wer zur Wahl steht: erst die, mit denen man zuletzt schrieb, dann das Adressbuch, dazu die eben gesuchten */
function picks() {
  const el = $('#gpick'), all = new Map(crew);
  if (!el) return;
  for (const r of rows()) if (!isGroup(r.peer) && r.peer !== mk().pubkey && person(r.peer)?.tag && !T.hidden(person(r.peer).address)) all.set(r.peer, short(r.peer));
  for (const c of contactRows()) { const k = c.address && S.keys.find((x) => x.address === c.address); if (k && k.pubkey !== mk().pubkey && !T.hidden(k.address)) all.set(k.pubkey, c.name); }
  if (put(el, [...all].slice(0, 40).map(([p, n]) => `<button type="button" class="${crew.has(p) ? 'on' : ''}" aria-pressed="${crew.has(p)}" data-p="${esc(p)}">${crew.has(p) ? '✓ ' : ''}${esc(n)}</button>`).join('') || '<span class="muted small">Nobody yet. Search for people first.</span>'))
    el.querySelectorAll('button').forEach((b) => { b.onclick = () => { if (crew.has(b.dataset.p)) crew.delete(b.dataset.p); else crew.set(b.dataset.p, short(b.dataset.p)); picks(); }; });
}
/** Ein Treffer des Suchfelds, waehrend das Formular offen ist */
function invitee(peer) {
  if (!person(peer)) { X.toast(`${label(peer)} has not turned on the messenger yet, so they cannot be in a group.`, 'wait'); return; }
  crew.set(peer, short(peer)); picks();
}
/** Rechts: Mitglieder und was man mit der Gruppe tun kann */
function groupPanel(el, g) {
  const boss = isAdmin(g), list = g.members.filter((m) => !g.left.has(m.address)), can = rich();
  const sum = JSON.stringify([g.id, list, g.v1, boss, can, S.keys.length, S.contacts.length]);
  // nichts Neues, oder hier hat jemand etwas angefangen: stehen lassen
  if ((el.dataset.g === sum && $('#gbox')) || el.querySelector('.ask') || (el.dataset.g && el.dataset.root === g.root && $('#gbox') && K.typedIn(el))) return;
  el.dataset.g = sum; el.dataset.root = g.root; el._html = null;
  el.innerHTML = `<div class="box" id="gbox"><h2>Group <span class="hx">${list.length}</span></h2><p class="name small-name">${esc(g.name)}</p>${g.v1.description ? `<p class="pbio">${esc(g.v1.description)}</p>` : ''}
    <div class="list">${list.map((m) => `<div class="li"><span>${m.key === mk().pubkey ? esc(arc().tag ? `@${arc().tag}` : 'You') : `<button type="button" class="link gwho" data-k="${m.key}" data-at="${esc(m.address)}">${esc(label(m.key, m.address))}</button>`}${m.key === mk().pubkey ? ' <span class="tag">you</span>' : ''}${G.isAdmin(g, m.key) ? ' <span class="tag ok">admin</span>' : ''}</span>${boss && m.key !== mk().pubkey ? `<button type="button" class="link grm" data-k="${m.key}" ${can ? '' : 'disabled'}>Remove</button>` : ''}</div>`).join('')}</div>
    <label for="gadd">Add people</label><div class="inrow"><input id="gadd" autocapitalize="none" spellcheck="false" placeholder="@name"><button type="button" class="alt sm" id="gago" ${can ? '' : 'disabled'}>Add</button></div>
    ${boss ? `<details><summary>Description</summary><textarea id="gdesc" rows="3" maxlength="500" aria-label="Description">${esc(g.v1.description)}</textarea><div class="row"><button type="button" class="alt sm" id="gds" ${can ? '' : 'disabled'}>Save description</button></div></details>` : ''}
    <div class="row"><button type="button" class="alt" id="gout" ${can ? '' : 'disabled'}>Leave group</button><button type="button" class="alt" id="ghide">Hide</button></div></div>`;
  K.remember(el);
  const box = $('#gbox'), redo = () => { el.dataset.g = ''; T.draw(); };
  el.querySelectorAll('.gwho').forEach((b) => { b.onclick = () => X.person(who(b.dataset.k, b.dataset.at)); });
  $('#ghide').onclick = () => { T.hide(`g:${g.root}`, g.name); X.toast(`“${g.name}” is hidden. “Hidden people” brings it back.`); };
  el.querySelectorAll('.grm').forEach((b) => { b.onclick = () => run(box, async () => { if (await groupRemove(box, g, [b.dataset.k])) { X.toast('Removed – everyone left gets the new key with the next block.'); redo(); } }); });
  $('#gago').onclick = () => run(box, async () => { await poll(); if (await groupAdd(box, S.book.find(g.root), split($('#gadd').value))) { X.toast('Invited – they see the group with the next block.'); redo(); } });
  $('#gadd').onkeydown = (e) => { if (e.key === 'Enter') $('#gago').click(); };
  if ($('#gds')) $('#gds').onclick = () => run(box, async () => {
    const description = $('#gdesc').value.trim();
    if (await transmit(box, S.book.update(g, { description }), `Change the description of “${g.name}”?`, [['Description', description || 'none']], 'Save')) { X.toast('Saved – the others see it with the next block.'); redo(); }
  });
  $('#gout').onclick = () => run(box, async () => { if (await groupLeave(box, g)) { X.toast(`You left “${g.name}”.`); redo(); } });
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
let seen = null;     // wen die rechte Seite zeigt, wie personOf sie nennt; null: man selbst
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
/** Bild eines Profils aus der Chain, sonst der Anfangsbuchstabe. Gezeigt wird nur, was wirklich ein Bild ist */
export function face(p, big) {
  const id = p?.profile?.p || '', name = (p?.profile?.n || p?.tag || '?').replace(/^@/, '');
  return `<span class="face${big ? ' big' : ''}" ${/^([0-9a-f]{64}|new\d+)$/.test(id) ? `data-pic="${id}"` : ''} aria-hidden="true">${esc([...name][0]?.toUpperCase() || '?')}</span>`;
}
export function faces(root) {
  root.querySelectorAll('.face[data-pic]').forEach(async (el) => {
    const id = el.dataset.pic;
    if (!pics.has(id)) {
      pics.set(id, fetch(`/r/git/blob/${id}`).then(async (r) => {
        if (!r.ok) throw new Error('no picture');
        const b = new Uint8Array(await r.arrayBuffer()), t = K.picType(b);
        if (!t || b.length > 2000000) throw new Error('no picture');
        return K.dataUrl(b, t);
      }));
      pics.get(id).catch(() => pics.delete(id));
    }
    try { const src = await pics.get(id), img = new Image(); img.src = src; img.alt = ''; await img.decode(); el.replaceChildren(img); } catch { /* Buchstabe bleibt */ }
  });
}
export const nameOf = (p) => p?.profile?.n || (p?.tag ? `@${p.tag}` : `${String(p?.address || '').slice(0, 12)}…`);
export const link = (u) => (/^https:\/\/[^\s"'<>]+$/.test(u || '') ? `<a href="${esc(u)}" target="_blank" rel="noopener noreferrer nofollow">${esc(u)}</a>` : esc(u || ''));
const fresh2 = (v) => ({ name: v?.n || '', bio: v?.b || '', url: v?.u || '', picture: v?.p || '', pic: null });

export async function people() {
  X.layout('people', ['My profile', 'People', 'Person'], seen ? 'R' : 'M');
  const { P } = X;
  P.L.innerHTML = '<div class="box" id="pform"><h2>My profile</h2><p class="muted">Loading …</p></div>';
  P.M.innerHTML = `<div class="box"><h2>Find people <span class="hx">${NAME}</span></h2><input id="pq" type="search" maxlength="60" autocapitalize="none" spellcheck="false" placeholder="Name or @name" aria-label="Search people"><div id="phits"></div></div>
    <div class="box" id="pbook"><h2>Address book</h2><p class="muted">Loading …</p></div><div class="box" id="pfol"><h2>Following</h2><p class="muted">Loading …</p></div><div class="box" id="pfan"><h2>Followers</h2><p class="muted">Loading …</p></div>`;
  P.R.innerHTML = '<div id="pcard"></div>';
  let t = null;
  $('#pq').oninput = () => { clearTimeout(t); t = setTimeout(hits, 350); };
  if (F) drawPeople();   // sofort der letzte Stand, das Neue kommt still dazu (E19)
  await loadPeople();
}
/** Das eigene Profil und wem man folgt. Ein @name, den heute niemand haelt, hat keine Adresse: dann steht er selbst fuer den Eintrag */
let asking = null;
const loadMe = () => (asking ??= (async () => {
  const s = S, [me, follows] = await Promise.all([get('profile'), get('follows')]);
  if (s !== S) return;
  follows.following.forEach((p) => { p.address ||= `@${p.tag}`; });
  F = { me, follows };
  // was der Block inzwischen zeigt, ist nicht mehr unterwegs
  for (const [k, on] of pending.follow) if (F.follows.following.some((p) => p.address === k) === on) pending.follow.delete(k);
  if (pending.profile != null && F.me.versions > pending.profile) pending.profile = null;
})().finally(() => { asking = null; }));
async function loadPeople() {
  try { await Promise.all([loadMe(), poll()]); } catch (e) {
    if (!F && $('#pform')) put($('#pform'), `<h2>My profile</h2><p class="msg wait">${esc(e.message)}</p>`);
    return;
  }
  drawPeople();
}
const asked = new Map();   // Adresse -> wann zuletzt nach ihrem Profil gefragt wurde
/** Fuer die Karte einer Person: ihr Profil, ob man ihr folgt. Was fehlt oder aelter als eine Minute ist, kommt nach, dann `then()` */
export function about(p, then) {
  const self = p.address === arc().address, s = S;
  if (!F) loadMe().then(() => { if (s === S && F) then(); }, () => {});
  if (!self && Date.now() - (asked.get(p.address) || 0) > 60e3) {
    asked.set(p.address, Date.now());
    get('profile', { who: p.address }).then((r) => { if (s !== S) return; known.set(p.address, { ...known.get(p.address), ...r }); then(); }, () => {});
  }
  return { ...(self ? F?.me : known.get(p.address)), follows: F && !self ? following(p.address) : null, wait: pending.follow.has(p.address) };
}
function drawPeople() {
  if (!$('#pform')) return;
  if (!inUse($('#pform'))) drawForm();
  drawBook(); drawLists(); drawCard();
  X.stats([['Following', String(F.follows.following.length), ''], ['Followers', String(F.follows.followers.length), ''], ['Profile', F.me.height != null ? 'published' : 'none', '']]);
}

function drawForm() {
  const el = $('#pform'), can = rich();
  if (!el) return;
  form ??= fresh2(F.me.profile);
  const head = F.me.height != null ? `<span class="hx">version ${F.me.versions}</span>` : '';
  if (!put(el, `<h2>My profile ${head}</h2>
    <div class="facerow">${face({ profile: { n: form.name, p: form.picture }, tag: arc().tag }, true)}<span><button type="button" class="alt sm" id="ppic" ${can ? '' : 'disabled'}>Choose picture</button>${form.picture ? ' <button type="button" class="link" id="pnop">Remove</button>' : ''}
      <input type="file" id="pfile" accept="image/png,image/jpeg,image/webp" class="hidden"><span class="muted small"><br>Cut to a square and made small. It goes out with your profile and stays on the chain for good.</span></span></div>
    <label for="pn">Display name</label><input id="pn" maxlength="64" value="${esc(form.name)}" placeholder="How people see you">
    <label for="pb">About</label><textarea id="pb" rows="4" maxlength="400" placeholder="A few words about you">${esc(form.bio)}</textarea>
    <label for="pu">Link</label><input id="pu" maxlength="200" inputmode="url" autocapitalize="none" spellcheck="false" value="${esc(form.url)}" placeholder="https://…">
    <div class="row"><button type="button" id="ppub" ${can ? '' : 'disabled'}>${F.me.height != null ? 'Publish changes' : 'Publish profile'}</button></div>
    ${pending.profile != null ? '<p class="wait small note">Your profile is on its way – it shows with the next block.</p>' : ''}
    <p class="muted small">Public on the ${NAME} chain: everyone in the Arcade network can read it, and older versions stay readable.${can ? '' : ` ${K.way(why(`Publishing needs some ${UNIT} for the fee (Wallet → First steps).`))}`}</p>`)) return;
  for (const [i, k] of [['pn', 'name'], ['pb', 'bio'], ['pu', 'url']]) $(`#${i}`).oninput = () => { form[k] = $(`#${i}`).value; };
  $('#ppic').onclick = () => $('#pfile').click();
  if ($('#pnop')) $('#pnop').onclick = () => { form.picture = ''; form.pic = null; drawForm(); };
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
  const type = K.picType(bytes), id = `new${++chosen}`;
  // 0.01 tARC je angefangenem kB kostet das Bild selbst, dazu die Netzgebuehr des Eintrags
  form.pic = { id, record: pictureRecord(bytes, type), b64: btoa(Array.from(bytes, (x) => String.fromCharCode(x)).join('')), url: await K.dataUrl(bytes, type), size: bytes.length, extra: Math.ceil(bytes.length / 1000) * 1000000 };
  form.picture = id;
  pics.set(id, Promise.resolve(form.pic.url));
  X.msg(box, '', 'muted');
  drawForm();
}
let chosen = 0;   // so oft wurde ein Bild gewaehlt
/** Bild und Profil mit einer Karte und der ganzen Gebuehr (E25). Das Bild geht zuerst hinaus; danach wird das Profil noch einmal gebaut, denn es kann
 *  dieselbe Coin brauchen */
async function publish(box) {
  const v = { name: form.name.trim(), bio: form.bio.trim(), url: form.url.trim(), picture: form.picture }, pic = form.pic?.id === form.picture ? form.pic : null;
  if (!v.name && !v.bio && !v.url && !v.picture) return X.msg(box, 'Please fill in something first.');
  if (v.url && !/^https:\/\/\S+$/.test(v.url)) return X.msg(box, 'The link must start with https://');
  if (pic) v.picture = '0'.repeat(64);   // so lang wird der Eintrag
  // A:// Version 1, Art 1: JSON mit den Feldern in dieser Reihenfolge
  const body = () => { const o = {}; if (v.bio) o.b = v.bio; if (v.name) o.n = v.name; if (v.picture) o.p = v.picture; if (v.url) o.u = v.url; return JSON.stringify(o); };
  if (utf8(body()).length > 900) return X.msg(box, 'That is too long for one entry on the chain – please shorten the text.');
  const k = await key(), fee = await K.feeFor(NET, {});
  const profile = async () => { const o = await post('profile', { ...v, rate: fee.rate }), want = record(`${DATA}${hexOf('A://')}11${hexOf(body())}`); return { offer: o.offer, ...sign(o, k, (s) => s === want, fee.rate) }; };
  let p = null, s = null;
  for (let ok = 'again'; ok === 'again';) {
    X.msg(box, 'Building the transaction …', 'wait');
    p = null;
    if (pic) {
      const o = await post('picture', { b64: pic.b64, rate: fee.rate });
      v.picture = o.blob;
      if (!o.there) p = { offer: o.offer, ...sign(o, k, (x) => x === pic.record, fee.rate, pic.extra) };
    }
    s = await profile();
    X.msg(box, '', 'muted');
    ok = await K.askFee(fee, (f) => X.confirmCard(box, 'Publish your profile?', [['Chain', `${NAME} (testnet)`], ['Name', v.name || '–'], ['About', v.bio.length > 80 ? `${v.bio.slice(0, 80)}…` : v.bio || '–'], ['Link', v.url || '–'],
      ['Picture', pic ? `new, ${K.bytes(pic.size)}, kept for good` : v.picture ? 'yes' : 'none'], ['Fee', `${p ? 'about ' : ''}${pep(s.fee + (p?.fee || 0))} ${UNIT}`]], 'Publish',
    { chain: NET, fee: f, details: p ? [['Transactions', `2 (the picture ${pep(p.fee)} ${UNIT}, the profile ${pep(s.fee)} ${UNIT})`]] : [] }));
    if (!ok) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return; }
  }
  if (p) {
    X.msg(box, 'Sending the picture …', 'wait');
    await sendTx(box, { b64: pic.b64, offer: p.offer, hex: p.hex }, 'picture');
  }
  if (pic) { pics.set(v.picture, Promise.resolve(pic.url)); form.picture = v.picture; form.pic = null; }
  try {
    if (p) s = await profile();
    X.msg(box, 'Sending …', 'wait');
    await sendTx(box, { offer: s.offer, hex: s.hex });
  } catch (e) { throw p ? new Error(`Your picture is on its way, but the profile did not go out: ${dot(e.message)} Please publish it again, the picture is not paid twice.`) : e; }
  X.msg(box, '', 'muted');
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
  el.querySelectorAll('.pwho').forEach((b) => { b.onclick = () => showCard(personOf(known.get(b.dataset.a))); });
  el.querySelectorAll('.pfb').forEach((b) => { b.onclick = () => run(el.closest('.box'), (box) => follow(box, known.get(b.dataset.a))); });
  faces(el);
}
function drawBook() {
  const el = $('#pbook'), l = contactRows();
  if (!el || !put(el, `<h2>Address book <span class="hx">${l.length}</span></h2>${l.length ? `<div class="list">${l.map((c) => `<div class="li prow">${face({ profile: { n: c.name } })}<button type="button" class="link pwho" data-a="${esc(c.address || `@${c.tag}`)}"><b>${esc(c.name)}</b><span class="muted small">${[c.tag && `@${esc(c.tag)}`, c.note && esc(c.note.length > 60 ? `${c.note.slice(0, 60)}…` : c.note)].filter(Boolean).join(' · ') || esc(c.address)}</span></button>${c.wait ? '<span class="tag wait">next block</span>' : ''}</div>`).join('')}</div>`
    : '<p class="muted">Empty. Open someone’s card and add them. Your address book is encrypted on the chain – only you can read it.</p>'}`)) return;
  el.querySelectorAll('.pwho').forEach((b) => { b.onclick = () => { const c = l.find((x) => (x.address || `@${x.tag}`) === b.dataset.a); if (c) showCard(personOf(c)); }; });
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
export async function follow(box, p) {
  const on = !following(p.address), was = F.follows.following.find((x) => x.address === p.address);
  // gefolgt wird dem @namen; abbestellt wird, was der Eintrag damals nannte
  const tag = String((on ? p.tag : was?.follow_key || p.tag) || '').replace(/^@/, '');
  if (!tag) throw new Error('Only people with an @name can be followed.');
  const start = `${DATA}${hexOf('A://')}${on ? '12' : '13'}`;
  const want = record(`${start}${hexOf(tag)}`);
  if (!await write(box, 'follow', { tag, on }, (s) => s === want, `${on ? 'Follow' : 'Unfollow'} ${nameOf(p)}?`, [['Who', p.tag ? `@${p.tag}` : p.address], ['Visible', 'public, everyone can see it']], on ? 'Follow' : 'Unfollow')) return;
  pending.follow.set(p.address, on);
  X.toast(`${on ? 'Following' : 'Unfollowed'} ${nameOf(p)} – counts with the next block.`);
  if (!$('#pform')) return;
  drawLists(); drawCard();
  if ($('#pq')?.value.trim() && found.length) drawHits('');
}
/** Rechts: die Karte dieser Person (person.js), ohne eine die eigene */
export function showCard(p) {
  seen = p?.self ? null : p;
  if (!$('#pform')) { location.hash = 'people'; return; }
  drawCard(); X.showPanel('R');
}
function drawCard() {
  const el = $('#pcard'), a = arc();
  if (!el || el.querySelector('.ask')) return;
  X.card(el, seen ? (seen.address ? personOf(seen) : seen) : { address: a.address, tag: a.tag || '', name: a.tag ? `@${a.tag}` : '', label: 'You', key: keyOn() ? mk().pubkey : '', self: true, no: '' }, 'people');
}
/** Von aussen (Activity, Senden): das Gespraech mit diesem @name oder dieser Adresse oeffnen; `said` steht schon im Schreibfeld */
export function talkTo(to, said = '') {
  const k = find(to);
  if (!k) return false;
  T.open(k.pubkey, said);
  return true;
}
/** Ein Link auf eine Person (/#who/…): ihre Karte im Bereich Leute. -> '' oder warum nicht */
export async function openLink(name) {
  let p = find(name);
  if (!p) { try { p = await get('profile', { who: name }); } catch (e) { return e.status === 404 ? `Nobody has the name ${name}.` : e.message; } }
  if (!p?.address) return `Nobody has the name ${name}.`;
  showCard(personOf(p));
  return '';
}
