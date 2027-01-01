// Nachrichten auf Kotia fuer den Messenger (talk.js, Paket 7): MoonBrix, Befehl 22. Sie gehen nur an IPs (name.tld), verschluesselt an den
// Schluessel der IP (mb_msgkey: ihr Nachrichten-Schluessel, sonst der, den ihr Besitzer zuletzt beim Senden gezeigt hat); die Box sieht nie, was
// drinsteht. Der Browser oeffnet die Nachrichten an die eigenen IPs mit dem Konto-Schluessel.
// Ein Gespraech gehoert der ADRESSE des anderen, nicht einem Namen: wer zwei Namen hat, ist eine Person (E24).
// Gesendetes liest der Absender auf jedem Geraet wieder von der Kette (Nutzer 2026-12-31; mb_sent, moonbrix.js openOwn), sobald es im Block steht.
// Die letzten 200 Texte behaelt dazu dieser Browser, je Wallet und verschluesselt mit einem Schluessel aus den 12 Woertern (Nutzer 2026-12-29): fuer
// die Zeit bis zum Block, und fuer alles vor dem 2026-12-31, das kennt kein anderes Geraet.
import * as C from './crypto.js?v=18';
import * as MB from './moonbrix.js?v=10';
import * as K from './kit.js?v=6';

export const id = 'k';
const MOST = 200, ROOM = 500_000;   // so viele gesendete Texte, zusammen hoechstens so viele Zeichen
const NO_NAME = 'This person has no name on Kotia, so there is no way to write to them.';
const tiny = (x) => String(x).slice(0, 16);

let X = null;   // aus app.js: mb, mbSend, splitName, nameOf (IP -> name.tld), acct, me, mine (mb_owner des Kontos), loadMine, unit, name (der Kette), chain, esc, msg, toast, putHtml, unlock, names() (Namen holen), changed(), full()
export let chain = 'kot', unit = 'KOT';
export function setup(x) { X = x; chain = x.chain; unit = x.unit; }

const empty = () => ({ mine: [], out: new Map(), outH: 0, seen: new Set(), wait: new Map(), n: 0, ready: false });   // out: Gesendetes von der Kette, txid -> Zeile
let box = empty();
const names = new Map(), nick = new Map();   // Adresse -> ihr gezeigter Name (mb_owner; null: keiner); -> ein Name, den jemand hier getippt hat
const all = new Map();                       // Adresse -> alle ihre Namen
const keys = new Map();                      // Adresse -> wohin und mit welchem Schluessel geschrieben wird
const mute = new Map();                      // Adresse -> warum man ihr noch nicht schreiben kann (kein Schluessel)
const on = new Map();                        // eigener Name -> hat er einen Schluessel?
const sent = K.safe({ prefix: 'arcade-talk:', label: 'arcade-talk-v1', changed: () => X.changed(), failed: () => X.full() });
export const open = (words, slot) => (sent.ready() ? Promise.resolve() : sent.open(words, slot));
export function forget() { sent.close(); box = empty(); [names, nick, all, keys, mute, on, prices].forEach((m) => m.clear()); }
export const ready = () => box.ready;

// ------------------------------------------------------------------ Wer das ist
/** Der gezeigte Name einer Adresse; null: sie hat keinen */
export async function nameFor(addr, again = false) {
  if (!names.has(addr) || again) { try { const o = await X.mb('mb_owner', [addr]); names.set(addr, o.shown || null); all.set(addr, (o.ips || []).map((x) => X.nameOf(x))); } catch { /* beim naechsten Mal */ } }
  return names.get(addr) ?? null;
}
const brief = (a) => `${String(a).slice(0, 10)}…`;
export const label = (peer) => names.get(peer) || nick.get(peer) || brief(peer);
export const short = label;
export const who = (peer) => (!peer ? null : { address: peer, name: names.get(peer) || nick.get(peer) || '', label: label(peer), no: names.has(peer) && !names.get(peer) && !nick.get(peer) ? NO_NAME : mute.get(peer) || '' });
/** Fuer die Karte einer Person: unter welchen Namen sie hier steht; kommt nach, dann `then()` */
export function about(p, then) {
  if (!names.has(p.address)) nameFor(p.address).then((n) => { if (n) then(); });
  return { names: all.get(p.address) || [] };
}
/** Ein Link auf eine Person (/#who/name.tld): ihre Karte neben dem Gespraech, auch wenn man ihr noch nicht schreiben kann; ein eigener Name geht an
 *  `own(ip)`. -> '' oder warum nicht */
export async function openLink(t, open, own) {
  try {
    const x = await named(t), { owner } = x.ip;
    if (owner === X.acct()?.address) { own(x.ip); return ''; }
    nick.set(owner, x.t);
    const [k] = await Promise.all([X.mb('mb_msgkey', [x.tld, x.who]), nameFor(owner)]);
    if (k?.key) mute.delete(owner); else mute.set(owner, noKey(x.t));
    open(owner);
    return '';
  } catch (e) { return e.message; }
}
const noKey = (t) => `Nobody can write to ${t} yet: its owner has not sent anything on ${X.name} so far.`;
/** name.tld -> {who, tld, t: beides zusammen, ip: mb_ip}; wirft, wenn ihn niemand hat */
async function named(to) {
  const n = X.splitName(to);
  if (!n) throw new Error('Messages go to names: write name.tld.');
  const t = `${n.who}.${n.tld}`, ip = await X.mb('mb_ip', [n.tld, n.who]);
  if (!ip) throw new Error(`Nobody has the name ${t} yet.`);
  return { ...n, t, ip };
}
/** name.tld -> {tld, ip, key, owner, label} */
async function look(to) {
  const { who: w, tld, t, ip } = await named(to), k = await X.mb('mb_msgkey', [tld, w]);
  if (!k?.key) throw new Error(noKey(t));
  mute.delete(ip.owner);
  return { tld, ip: ip.ip, key: k.key, owner: ip.owner, label: t };
}
/** Wohin eine Nachricht an diese Person geht. Gehoert ihr Name inzwischen jemand anderem, geht nichts an ihn */
async function target(peer, now = false) {
  const c = keys.get(peer);
  if (c && !now && Date.now() - c.at < 60e3) return c;
  let t = null;
  if (nick.has(peer)) { t = await look(nick.get(peer)).catch(() => null); if (t?.owner !== peer) { nick.delete(peer); t = null; } }
  if (!t) {
    const n = await nameFor(peer, now);
    if (!n) throw new Error(NO_NAME);
    t = await look(n);
    if (t.owner !== peer) throw new Error(`${n} belongs to someone else now. Nothing was sent.`);
  }
  keys.set(peer, { ...t, at: Date.now() });
  return t;
}
/** Ist das ein ganzer Name? -> name.tld, sonst '' */
export const name = (q) => { const n = /^[^\s.][^\s]*\.[^\s.]+$/.test(q.trim()) && X.splitName(q); return n ? `${n.who}.${n.tld}` : ''; };
export async function full(q) {
  const t = await look(q);
  nick.set(t.owner, t.label);
  await nameFor(t.owner);
  return { peer: t.owner };
}
/** Leute, mit denen man hier schon geschrieben hat */
export const partners = () => [...new Set(rows().map((r) => r.peer))];
export const find = (q) => partners().map((p) => ({ peer: p, address: p, name: label(p), sub: names.get(p) || nick.get(p) ? 'you have written before' : 'has no name' })).filter((p) => p.name.toLowerCase().includes(q));
export const knows = () => false;
export const rooms = () => [];
export const hint = 'To write to someone, type their name above, for example anna.lwq.';
export function why() {
  const m = X.me();
  return !m || m.confirmed == null ? `The ${X.name} node is not answering right now. Your coins are safe.` : m.confirmed + (m.unconfirmed || 0) > 0 ? '' : `To write you need some ${unit} for the fee (Wallet → First steps).`;
}
export const state = () => (!X.mine() ? '–' : X.mine().ips?.length ? 'on' : 'no name');

// ------------------------------------------------------------------ Was da ist
/** Das Neueste zuerst. Eigene stehen hinter dem, was beim Senden schon da war: `after` (Block der letzten), `behind` (was da noch wartete) */
export function rows() {
  const me = X.acct()?.address, own = [...sent.map()].map(([txid, x]) => ({ ...x, txid })).sort((a, b) => a.t - b.t), mine = sent.map();
  const out_ = [...box.out.values()].filter((x) => !mine.has(x.txid)).map((x) => ({ in: false, id: x.txid, peer: x.owner, at: x.owner, text: x.text, to: x.to, h: x.h, t: x.time || 0, n: x.n }));
  const inc = [...box.mine, ...[...box.wait.values()].filter((x) => x.text != null)].filter((x) => !mine.has(x.txid) && !box.out.has(x.txid))
    .map((x) => ({ in: x.from !== me, id: x.txid, peer: x.from, at: x.from, text: x.text, to: x.to, h: x.h ?? Infinity, t: x.time || x.last || 0, n: x.n })).concat(out_).sort((a, b) => (a.h === b.h ? a.n - b.n : a.h - b.h));
  const out = [];
  let k = 0, from = -1;
  const at = own.map((x) => { inc.forEach((r, i) => { if (i > from && (r.h <= x.after || x.behind?.includes(tiny(r.id)))) from = i; }); return from; });
  for (let i = -1; i < inc.length; i++) {
    if (i >= 0) out.push(inc[i]);
    for (; k < own.length && at[k] <= i; k++) { const x = own[k]; out.push({ in: false, id: x.txid, peer: x.owner, at: x.owner, text: x.text, to: x.to, h: 0, t: Math.floor(x.t / 1000) }); }
  }
  return out.reverse();
}

/** Neue Nachrichten an die eigenen IPs holen und oeffnen */
export async function poll() {
  if (!X.acct()) return;
  const b = box;
  if (!X.mine()) await X.loadMine();
  if (!X.mine()) throw new Error(`The ${X.name} node is not answering right now. Your messages are safe.`);   // sonst zaehlte beim naechsten Mal alles Alte als neu
  for (const x of X.mine().ips || []) {
    for (const it of await X.mb('mb_messages', [x.tld, x.ip])) {
      if (b !== box) return;   // inzwischen abgemeldet
      if (b.seen.has(it.txid)) continue;
      b.seen.add(it.txid);
      const text = await MB.open(C.secp256k1, X.acct().priv, it.cipher);
      if (text == null) continue;   // nicht fuer diesen Schluessel (z. B. an einen frueheren Besitzer der IP)
      await nameFor(it.from);
      if (b !== box) return;
      b.mine.push({ ...it, text: clean(text), to: X.nameOf(x), n: b.n++ });
      b.wait.delete(it.txid);
    }
  }
  await sentBefore(b);
  if (b !== box) return;
  await waits(b);
  if (b !== box) return;
  b.ready = true;
  for (const x of sent.map().values()) if (!names.has(x.owner)) { nick.set(x.owner, x.to); nameFor(x.owner).then(() => { if (b === box) X.changed(); }); }
}
/** Was dieses Konto gesendet hat, von der Kette; ab dem hoechsten Block, den es schon kennt. Ein Knoten, der das nicht kann, haelt nichts auf */
async function sentBefore(b) {
  const { address, priv } = X.acct();
  let l;
  try { l = await X.mb('mb_sent', [address, b.outH]); } catch { return; }
  for (const it of (l || []).reverse()) {
    if (b !== box) return;
    if (b.out.has(it.txid) || !it.key || !it.cipher) continue;
    const text = await MB.openOwn(C.secp256k1, priv, C.hexToBytes(it.key), it.cipher);
    b.outH = Math.max(b.outH, it.h);
    if (text == null) continue;
    if (!sent.map().has(it.txid)) { await nameFor(it.to); if (b !== box) return; }
    b.out.set(it.txid, { txid: it.txid, owner: it.to, to: X.nameOf(it), text: clean(text), h: it.h, time: it.time, n: b.n++ });
  }
}
const clean = (t) => String(t || '').replace(/[\u0000-\u0008\u000b-\u001f]/g, '');
/** Was im Mempool an die eigenen IPs wartet (Nutzer 2026-12-24), jedes Mal alles. -> {changed, gone: etwas wartet dort nicht mehr}. Was fehlt,
 *  bleibt noch eine Minute stehen: meist steht es gerade in einem Block, den die Seite noch nicht las */
async function waits(b) {
  const ips = X.mine()?.ips || [], out = { gone: false, changed: false };
  let list = [];
  if (ips.length) { try { list = await X.mb('mb_waiting', [ips.slice(0, 500).map((x) => [x.tld, x.ip])]); } catch { return out; } }
  const there = new Set(list.map((it) => it.txid)), now = Date.now();
  for (const it of list) {
    if (b !== box || !X.acct()) return out;
    if (b.seen.has(it.txid)) continue;
    const w = b.wait.get(it.txid);
    if (w) { w.asked = now; continue; }
    const x = ips.find((i) => i.tld === it.tld && i.ip === it.ip), e = { ...it, h: null, text: null, to: x ? X.nameOf(x) : '', asked: now, last: Math.floor(now / 1000), n: b.n++ };
    b.wait.set(it.txid, e);
    const text = await MB.open(C.secp256k1, X.acct().priv, it.cipher);
    if (text == null) continue;
    await nameFor(it.from);
    e.text = clean(text); out.changed = true;
  }
  for (const [txid, w] of b.wait) {
    if (there.has(txid)) continue;
    if (w.text != null && now - w.asked < 60000) { out.gone = true; continue; }
    b.wait.delete(txid);
    out.changed ||= w.text != null;
  }
  return out;
}
let busy = false;
export async function quick() {
  const b = box;
  if (busy || !b.ready || !X.acct()) return false;
  busy = true;
  try {
    const w = await waits(b), had = b.mine.length;
    if (b !== box) return false;
    if (w.gone) await poll();
    return w.changed || b.mine.length !== had;
  } finally { busy = false; }
}

// ------------------------------------------------------------------ Schreiben
const command = async (t, text) => ({ cmd: 'message', tld: t.tld, ip: t.ip, cipher: await MB.seal(C.secp256k1, X.acct().priv, C.hexToBytes(t.key), text) });
const prices = new Map();   // "Satz Laenge" -> {fee, at}: gleich lang kostet gleich viel, solange dieselben Coins da liegen
export async function quote(peer, text, rate) {
  const c = await command(await target(peer), text), k = `${rate} ${c.cipher.length}`, had = prices.get(k);
  if (had && Date.now() - had.at < 60e3) return { fee: had.fee };
  const { fee } = await X.mbSend(null, c, { dry: true, fee: { rate, own: true } });
  prices.set(k, { fee, at: Date.now() });
  return { fee };
}
export async function send(el, peer, text, { fee, ask }) {
  X.msg(el, `Looking up ${label(peer)} …`, 'wait');
  const t = await target(peer, true), newest = Math.max(0, ...box.mine.map((x) => x.h || 0)), behind = [...box.wait.values()].filter((x) => x.text != null).map((x) => tiny(x.txid));
  const lonely = !!X.mine() && !X.mine().ips?.length;
  const r = await X.mbSend(el, await command(t, text), { what: `Send message to ${t.label}?`, lines: [['Length', `${[...text].length} characters`]], ask, fee,
    more: lonely ? { text: 'They cannot answer you, you have no name yet.', button: 'Choose a name', act: X.names } : null });
  if (!r) return false;
  await sent.change((m) => {
    m.set(r.txid, { to: t.label, owner: peer, text, t: Date.now(), after: newest, ...(behind.length ? { behind } : {}) });
    const old = [...m].sort((a, b) => a[1].t - b[1].t);
    let size = old.reduce((n, [, x]) => n + x.text.length, 0);
    while (old.length > 1 && (old.length > MOST || size > ROOM)) { const [k, x] = old.shift(); size -= x.text.length; m.delete(k); }
  });
  return true;
}

// ------------------------------------------------------------------ Rechts: unter welchen Namen man hier Post bekommt
/** `small`: ein Gespraech ist offen, dann steht hier nur, was fehlt */
export function own(el, small = false) {
  const mine = X.mine(), ips = mine?.ips || [], off = ips.filter((x) => on.get(X.nameOf(x)) === false);
  el.classList.toggle('hidden', small && !!mine && ips.length > 0 && !off.length);
  for (const x of ips) if (!on.has(X.nameOf(x))) { on.set(X.nameOf(x), null); X.mb('mb_msgkey', [x.tld, x.ip]).then((k) => { on.set(X.nameOf(x), !!k?.key); if (!k?.key && el.isConnected) own(el, small); }, () => on.delete(X.nameOf(x))); }
  if (el.querySelector('.ask')) return;
  if (!X.putHtml(el, `<h2>Messenger</h2>${!mine ? '<p class="muted">Loading …</p>'
    : ips.length ? `<p class="msg ok">People write to ${X.esc(mine.shown)}${ips.length > 1 ? ` and your other ${ips.length - 1} name${ips.length > 2 ? 's' : ''}` : ''}.</p>`
      : '<p class="muted">Without a name nobody can write to you yet.</p><div class="row"><button type="button" class="alt" id="getname">Get a name</button></div>'}
    ${off.map((x, i) => `<p class="muted small">Nobody can write to ${X.esc(X.nameOf(x))} yet: it has no key.</p><div class="row"><button type="button" class="alt" data-k="${i}">Turn on messages</button></div>`).join('')}`)) return;
  if (el.querySelector('#getname')) el.querySelector('#getname').onclick = X.names;
  // nur, wo eine IP noch keinen Schluessel hat (z. B. geschenkt bekommen und nie etwas gesendet): Befehl 12
  el.querySelectorAll('[data-k]').forEach((b) => {
    b.onclick = async () => {
      const x = off[Number(b.dataset.k)], n = X.nameOf(x);
      try {
        const r = await X.mbSend(el, { cmd: 'msgKey', tld: x.tld, ip: x.ip, key: C.hexToBytes(X.acct().pub) }, { what: `Turn on messages for ${n}?`, lines: [['What happens', 'your public key is written to the name, so people can encrypt messages for you']] });
        if (r) { b.disabled = true; X.toast(`Messages for ${n} – on with the next block.`); }
      } catch (e) { X.msg(el, e.message); }
    };
  });
}
