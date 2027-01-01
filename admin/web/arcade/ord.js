// Ordinals im Wallet (Plan /state/log/ord-tool-plan-2026-12-11.md, Nutzer 2026-12-11 "Ja, so bauen"): der Reiter auf tLTC und tBTC, seit
// 2026-12-20 auch Litecoin main. Es gilt nur die Native-SegWit-Adresse des offenen Accounts, egal was unter "Coins" gewaehlt ist (Ord ist auf
// SegWit beschraenkt; Taproot nur im Hintergrund fuer Commit und Reveal, nie waehlbar).
//
// Seit Paket 6 (Plan /state/log/website-plan-2026-12-26.md): in der Mitte steht, was man hat (Inscriptions | Tokens | Runes | Names), rechts das
// Angeklickte mit seinen Knoepfen, alles schon ausgefuellt, oder "New …" (parts.js). Was zusammengehoert, bestaetigt man einmal (steps.js).
// Was die Seite selbst rechnet, prueft und unterschreibt, steht in ordsign.js.
//
// Vorschau: Text als Text, Bilder nur als <img> (dort laufen keine Skripte), eine Seite erst auf Knopfdruck im Sandkasten.
import * as W from './wallet.js?v=19';
import * as T from './ordtx.js?v=5';
import * as M from './blockmap.js?v=1';
import * as MB from './moonbrix.js?v=10';
import * as KIT from './kit.js?v=6';
import * as S from './ordsign.js?v=3';
import * as ST from './steps.js?v=4';
import * as PT from './parts.js?v=4';
import * as P from './packs.js?v=1';

// Helfer aus app.js: {api, esc, msg, toast, note, unlock, loadParams, chainParams, chain, acct, pot, all, panel, txLink, openAccount, fate, flying, going}
let X = null, revealTimer = null;
export function setup(x) {
  X = x;
  ST.kind('runemint', runeMint, { most: (_, rate) => 10000 + Math.ceil(400 * rate) });
  ST.kind('runesend', runeSend, { most: (_, rate) => 20000 + Math.ceil(900 * rate) });
  ST.kind('etch', etch, { most: (_, rate) => 10000 + Math.ceil(900 * rate) });
  P.setup({ ...x, F, load, sendInsc, xa, rescue: RESCUE, wire, itsFate: fate, GOING });
  ST.kind('recover', recover, { most: (_, rate) => Math.ceil(600 * rate) });
  if (revealTimer || !X.note) return;
  X.note.register('reveal', REVEAL);
  revealTimer = setInterval(revealTick, 60_000);
}
const e = (v) => X.esc(v), at = (el, q) => el.querySelector(q), enc = (t) => new TextEncoder().encode(t);
const ask = (op, body) => X.api(`/api/ord/${op}`, body);
const TEXT = 'text/plain;charset=utf-8', MAX_FILE = 397000;
const SUBS = [['insc', 'Inscriptions'], ['tok', 'Tokens'], ['runes', 'Runes'], ['names', 'Names']], PACKS = ['packs', 'Packs'];   // Packs nur, wo es welche gibt (packs.js)
// Unser Ordinals-Explorer (2026-12-24), immer in einem neuen Tab: das Wallet bleibt offen
const XPL = { ltc: '', ltctest: '/tltc', btctest: '/tbtc' };
const href = (path, chain = X.chain()) => `/ord-explorer${XPL[chain]}/${path}`;
const xa = (path, html, chain) => `<a href="${e(href(path, chain))}" target="_blank" rel="noopener">${html}</a>`;
const coins = (me, v) => ST.coins(me.chain, v), many = (n, one) => `${KIT.fmt(n)} ${one}${Number(n) === 1 ? '' : 's'}`;
/** Eine Menge als Text -> BigInt in der kleinsten Einheit; LTC-20 hat bis zu 18 Stellen, eine Rune bis zu 38 */
const units = (dec) => (t) => {
  if (!t) throw new Error('Please enter an amount.');
  const [i, f = ''] = t.split('.');
  if (f.replace(/0+$/, '').length > dec) throw new Error(dec ? `At most ${dec} places after the point.` : 'Whole pieces only.');
  const v = BigInt(i + f.slice(0, dec).padEnd(dec, '0'));
  if (v < 1n) throw new Error('The amount must be more than 0.');
  return v;
};

// ------------------------------------------------------------------ Welche Adresse, und was dort liegt
const addrs = new WeakMap(), places = new Map();   // Account -> {Kette: seine Adresse}; "Kette Adresse" -> ihr Stand
function addrOf(chain, who) {
  if (!who) return '';
  if (!addrs.has(who)) addrs.set(who, {});
  const l = addrs.get(who);
  if (!l[chain]) try { l[chain] = ST.senderOn(chain, who); } catch { return ''; }   // die Kettenparameter fehlen noch
  return l[chain];
}
/** The background Taproot address (BIP86): computed here from the words, kept nowhere */
function tapOf(chain, who) { try { const k = ST.keysOf(chain, who); return W.addressOf(k.c, 'taproot', k.tap); } catch { return ''; } }
/** Die offene Adresse: {chain, addr, who: ihr Account (er unterschreibt), data: /api/ord/view, ver: zaehlt mit jedem neuen Stand} oder null */
function here() {
  const chain = X.chain(), who = X.pot(), addr = addrOf(chain, who), key = `${chain} ${addr}`;
  if (!addr) return null;
  if (!places.has(key)) places.set(key, { key, chain, addr, who, tap: tapOf(chain, who), data: null, at: 0, ver: 0, sig: '', run: null });
  return places.get(key);
}
/** Alles auf dieser Adresse, eine Frage zugleich; `old`: so alt darf der Stand sein (ms) */
function load(me, old = 3000) {
  if (me.data && Date.now() - me.at < old) return Promise.resolve(me.data);
  return me.run ??= ask('view', { chain: me.chain, address: me.addr, taproot: me.tap }).then((d) => {
    d.names?.sort((x, y) => (x.inscription_id < y.inscription_id ? -1 : 1));   // die Box nennt sie jedes Mal in anderer Reihenfolge
    const sig = JSON.stringify(d);
    if (sig !== me.sig) { me.sig = sig; me.ver += 1; }
    me.data = d; me.at = Date.now();
    if (here() === me) F.count({ insc: d.total, tok: held(d).length, runes: (d.runes || []).length, names: (d.names || []).length + (d.maps || []).length });
    return d;
  }).finally(() => { me.run = null; });
}
const spot = (k) => PT.spot(`ord ${here()?.key || ''} ${k}`);
let shown = '';   // der offene Unterreiter
const F = PT.frame({ id: 'dsub', get subs() { return P.here(X?.chain()) ? [...SUBS, PACKS] : SUBS; }, note: (k) => { shown = k; return ''; }, fn: () => ({ insc, tok: tokens, runes, names, packs: (v, a) => P.draw(v, a, here(), spot('packs')) }), key: (k) => `${here()?.key || ''} ${k}`, who: () => `${X.chain()} ${X.pot()?.n || 0}`, spot,
  stand: () => { const me = here(); return load(me, 1000).then(() => P.stand(me.chain)).then((p) => `${me.ver} ${p}`); }, ready: () => !!here() });
export const { news, choose } = F, refresh = () => F.tick();
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { F.forget(); P.forget(); places.clear(); texts.clear(); says.clear(); pre.clear(); want = null; }

let want = null;   // aus der Muenzliste heraus (B19): was auf diesem Coin liegt, soll gleich aufgehen
/** Beim naechsten Zeichnen: die Inschrift auf `coin` ({txid, vout, held}); liegen dort nur Runes, ihre Liste; ohne ihn die Liste der Inschriften */
export function find(coin = null) { want = coin; F.choose('insc'); }
export function draw(view, act) {
  const chain = X.chain();
  if (shown === 'packs' && !P.here(chain)) F.choose('insc');   // auf dieser Kette gibt es keine
  F.draw(view, act);
  // gibt es hier Packs, kommt ihr Unterreiter dazu, sobald die Box es sagt
  if (X.pot() && P.here(chain) === null) P.ask(chain).then((yes) => { if (yes && X.chain() === chain && view.isConnected && !view.classList.contains('hidden') && !want) F.draw(view, act); }, () => {});
  const c = want;
  want = null;
  if (c) X.loadParams().then(() => here() && load(here(), 60e3)).then((d) => {
    const i = d?.inscriptions?.find((x) => String(x.satpoint || '').startsWith(`${c.txid}:${c.vout}:`));
    if (i) F.go('insc', i.id); else if (/rune/i.test(c.held || '')) F.go('runes');
  }, () => {});
}
/** Was mit einem Ding gerade geschieht (activity.js) */
const fate = (me, item) => X.fate(me.chain, item, { n: me.who.n }), flying = (me, item) => X.flying(me.chain, item, me.who.n), coming = (me, prefix) => X.going(me.chain, prefix, me.who.n);
const GOING = '<span class="going">sending …</span>';

// ------------------------------------------------------------------ Was eine Inschrift ist
const nameText = (n) => (typeof n === 'string' ? n : n?.name || '');
const mapHeight = (m) => String(m?.claim?.litemap_number ?? m?.claim?.bitmap_number ?? '');   // the index gives the claimed block as litemap_number (for .bitmap too)
const text18 = (raw) => KIT.fmt(S.amt(raw, 18));
const texts = new Map();   // "Kette Inschrift" -> Promise ihres Inhalts (er aendert sich nie)
const says = new Map();    // "Kette Inschrift" -> was ihr Text ueber Token sagt ({op, tick, amt, …}), sonst null
function content(chain, id) {
  const key = `${chain} ${id}`;
  if (!texts.has(key)) {
    if (texts.size > 300) texts.delete(texts.keys().next().value);
    texts.set(key, ask('content', { chain, id }).then((c) => {
      let j = null;
      if (c.text != null && c.text.length < 1000) try { j = JSON.parse(c.text); } catch { /* gewoehnlicher Text */ }
      says.set(key, j && typeof j === 'object' && /^(ltc-20|brc-20)$/i.test(j.p) ? j : null);
      return c;
    }).catch((err) => { texts.delete(key); throw err; }));
  }
  return texts.get(key);
}
/** Die kleinen Texte in dieser Liste sagen, was ihre Inschrift ist (LTC-20). Kurz auf sie warten; was laenger braucht, kommt nach */
async function readNotes(me, list) {
  const l = list.filter((i) => /^(text\/plain|application\/json)/.test(i.content_type || '') && (i.content_length || 0) < 1000 && !i.name && !i.map && !says.has(`${me.chain} ${i.id}`));
  if (!l.length) return;
  let late = false;
  const all = Promise.allSettled(l.map((i) => content(me.chain, i.id))).then(() => { if (late && l.some((i) => says.has(`${me.chain} ${i.id}`))) F.again(); return false; });
  late = await Promise.race([all, ST.sleep(1.2).then(() => true)]);
}
/** Was sie ist und was mit ihr mitgeht (C9): Name, Block, Transfer. {t: wie sie heisst (sonst nur ihre Nummer), map: Hoehe, open | used, note} */
function what(i, d) {
  if (i.name) return { t: nameText(i.name), note: 'The name goes along.' };
  if (i.map) { const h = mapHeight((d.maps || []).find((m) => m.inscription_id === i.id)); return { t: h ? `${h}${d.map_suffix || ''}` : 'Block claim', map: h, note: 'The block goes along.' }; }
  const open = (d.transfers || []).find((x) => x.inscription_id === i.id);
  if (open) { const n = `${text18(open.amount)} ${open.tick}`; return { t: `Transfer ${n}`, open, note: `${n} go to whoever gets it.` }; }
  const j = says.get(`${d.chain} ${i.id}`), cut = (s) => String(s ?? '').slice(0, 40);
  if (j?.op === 'transfer') return { t: `Transfer ${cut(j.amt)} ${cut(j.tick)}`, used: !!d.transfers, note: d.transfers ? 'This transfer is used or not valid: sending it moves no tokens.' : '' };
  if (j?.op === 'deploy') return { t: `Deploy ${cut(j.tick)}`, note: String(j.self_mint) === 'true' ? `Whoever holds this inscription can mint ${cut(j.tick)}.` : '' };
  if (j?.op === 'mint') return { t: `Mint ${cut(j.amt)} ${cut(j.tick)}`, note: 'The minted tokens stay with you: sending this inscription moves none.' };
  return { t: '', note: i.rune ? `It came with the rune ${i.rune}. The rune itself does not go along.` : '' };
}
const kindOf = (t) => { const m = String(t || '').split(';')[0]; return /^text\/html/.test(m) ? 'web page' : /^image\//.test(m) ? 'picture' : /^audio\//.test(m) ? 'sound' : /^video\//.test(m) ? 'video' : /^text\//.test(m) ? 'text' : m || 'file'; };
const no = (i) => `#${i.number}`, called = (i, w) => w.t || no(i);

// ---- Bilder: die Inhalte liefert der eigene Weg /content/ (eigene Sicherheits-Kopfzeilen), die Blockbilder rechnet blockmap.js
const amounts = new Map();   // "Kette Hoehe" -> Promise auf die Betraege je Transaktion
let queue = Promise.resolve();
/** Ein Blockbild (.litemap / .bitmap) als Canvas; einer nach dem anderen, jeder ist ein gelesener Block auf der Box -> {pic, n: Transaktionen} */
async function blockMap(chain, height) {
  const key = `${chain} ${height}`;
  if (!amounts.has(key)) {
    const run = queue.then(() => ask('mapblock', { chain, height: String(height) }));
    queue = run.catch(() => {});
    amounts.set(key, run.catch((err) => { amounts.delete(key); throw err; }));
  }
  const { values } = await amounts.get(key), pic = document.createElement('canvas');
  M.draw(pic, values, M.COLOUR[chain] || M.COLOUR.ltc);
  pic.setAttribute('aria-label', `Block ${height}: ${values.length} transactions`);
  return { pic, n: values.length };
}
/** Kleines Bild zu einer Kennung: "map <Hoehe>" oder eine Inschrift */
const thumbOf = (me) => async (k) => {
  if (k.startsWith('map ')) return { pic: (await blockMap(me.chain, k.slice(4))).pic.toDataURL() };
  const i = me.data?.inscriptions?.find((x) => x.id === k), pic = { pic: `/content/${k}` };
  if (i?.map) { const h = what(i, me.data).map; if (h) return { pic: (await blockMap(me.chain, h)).pic.toDataURL() }; }
  if (i && /^image\//.test(i.content_type || '')) return pic;
  if (i && (!/^text\/(?!html)|json/.test(i.content_type || '') || (i.content_length || 0) > 20000)) return { mime: i.content_type };
  const c = await content(me.chain, k);
  return /^image\//.test(c.content_type || '') ? pic : { mime: c.content_type, text: c.text };
};
/** Rechts, gross */
async function big(el, me, i, w) {
  if (w.map) {
    const { pic, n } = await blockMap(me.chain, w.map), box = document.createElement('div'), p = document.createElement('p');
    box.className = 'dbig'; pic.className = 'dimg'; box.append(pic);
    p.className = 'muted small cap'; p.textContent = `${many(n, 'transaction')}, one square each (bigger = more paid out).`;
    return el.replaceChildren(box, p);
  }
  return PT.view(el, { mime: i.content_type, name: called(i, w), size: i.content_length || 0, url: `/content/${i.id}` });
}

// ------------------------------------------------------------------ Inscriptions
async function insc(v, a) {
  const me = here(), s = spot('insc'), d = await load(me), all = d.inscriptions || [], most = 23 + (s.more || 0), l = all.slice(0, most);
  await readNotes(me, l);
  // neueste zuerst, verbrauchte Transfers am Ende
  const shown = l.map((i) => ({ i, w: what(i, d) })).sort((x, y) => !!x.w.used - !!y.w.used);
  const soon = coming(me, 'insc new').filter((w) => !all.some((i) => i.id.startsWith(w.txid)));
  v.innerHTML = `${hint(d)}<h2>Your inscriptions</h2><div class="tiles">${PT.plus('New inscription', 'Drop a file here or click', true)}${soon.map((w) => PT.coming(w.title, { tile: true })).join('')}
    ${shown.map(({ i, w }) => PT.tile({ key: i.id, title: called(i, w), thumb: i.id, sub: fate(me, `insc ${i.id}`)?.busy ? GOING : `${w.t ? no(i) : e(kindOf(i.content_type))}${w.open ? ' · ready to send' : w.used ? ' · used' : ''}` })).join('')}</div>${all.length > l.length ? PT.MORE : ''}
    <p class="muted small">${!d.total ? (soon.length ? 'Nothing else on' : 'No inscription yet on') : d.more ? `The newest ${all.length} of ${many(d.total, 'inscription')} on` : `${many(d.total, 'inscription')} on`} ${xa(`address/${me.addr}`, 'your address')}.</p>${RESCUE}`;
  wire(v, me);
  PT.more(v, s, 24, () => F.again());
  PT.dropOn(at(v, '.new'), (f) => { if (!f.length) return; Object.assign(PT.draft(s, 'new'), { file: null, fileMore: f, text: '' }); go(''); });
  PT.thumbs(v, `ord ${me.chain}`, thumbOf(me));
  const go = await PT.picks(v, a, s, (id, x) => (id ? one(a, s, me, d, id) || theirs(a, s, me, id, x, all.length) : newInsc(a, s, me)),
    (id) => (s.asked === id && !all.some((i) => i.id === id) ? X.api(`/ord-explorer/api/${{ ltc: 'ltc', ltctest: 'tltc', btctest: 'tbtc' }[me.chain]}/inscription/${id}`).catch((err) => { if (KIT.later(err)) throw err; return null; }) : null));
  return go;
}
/** Aus dem Explorer (LW6): eine Inschrift, die jemand anderem gehoert (oder hier nicht unter den neuesten steht). Ansehen geht, verschicken nicht */
function theirs(a, s, me, id, x, n) {
  const i = x?.inscription, c = me.chain, mine = i?.address === me.addr;
  if (s.asked !== id || !i) return PT.lost(a, s, id, 'Inscription', `There is no such inscription on ${ST.nameOf(c)}.`);
  a.innerHTML = `${PT.head(no(i))}<div class="shot" data-keep="${e(`insc ${c} ${id}`)}"></div><p class="cap muted small">${e(kindOf(i.effective_content_type || i.content_type))} · block ${xa(`block/${i.height}`, e(KIT.fmt(i.height)))} · ${xa(`inscription/${id}`, 'Explorer')}</p>
    ${i.address ? `<div class="kv"><b>Belongs to</b><span class="brk">${xa(`address/${i.address}`, e(X.nameOf(i.address) || PT.short(i.address)))}</span></div>` : ''}
    <p class="muted small">${mine ? `It is not among the newest ${KIT.fmt(n)} inscriptions of this address, so it cannot be sent from here yet.` : i.address ? 'Only the address that holds it can send it.' : 'It lies on no address any more.'}</p>`;
  big(at(a, '.shot'), me, { id, number: i.number, content_type: i.effective_content_type || i.content_type, content_length: i.content_length }, { t: '' }).catch((err) => { const y = at(a, '.shot'); if (y && !y.firstChild) y.innerHTML = `<div class="dbig"><p class="muted">${e(KIT.say(err.message))}</p></div>`; });
  return true;
}
/** Rechts: eine Inschrift. false: sie liegt nicht mehr hier */
function one(a, s, me, d, id) {
  const i = (d.inscriptions || []).find((x) => x.id === id), f = fate(me, `insc ${id}`), c = me.chain;
  me.titles ??= new Map();
  if (!i) return PT.gone(a, c, f, me.titles.get(id) || 'Inscription');
  const w = what(i, d), t = called(i, w);
  me.titles.set(id, t);
  a.innerHTML = `${PT.head(t, w.t ? no(i) : '')}<div class="shot" data-keep="${e(`insc ${c} ${id}`)}"></div><p class="cap muted small">${e(kindOf(i.content_type))} · block ${xa(`block/${i.height}`, e(KIT.fmt(i.height)))} · ${xa(`inscription/${id}`, 'Explorer')}</p>
    ${w.note ? `<p class="small">${e(w.note)}</p>` : ''}${f?.busy ? PT.fateLine(c, f, t) : ''}<div class="dd"></div>
    ${PT.extra(`<div class="kv"><b>Number</b><span>${e(no(i))}</span><b>ID</b><span class="mono brk">${e(id)}</span><b>Type</b><span>${e(i.content_type || '?')}${i.delegate ? ' · shown from another inscription' : i.content_length != null ? ` · ${e(PT.size(i.content_length))}` : ''}</span>
      ${i.rune ? `<b>Rune</b><span>${xa(`rune/${encodeURIComponent(i.rune)}`, e(i.rune))}</span>` : ''}${i.value ? `<b>Its coin</b><span>${e(coins(me, i.value))}</span>` : ''}<b>Lies at</b><span class="mono brk">${e(i.satpoint || '')}</span></div>`, false, 'Details')}`;
  big(at(a, '.shot'), me, i, w).catch((err) => { const x = at(a, '.shot'); if (x && !x.firstChild) x.innerHTML = `<div class="dbig"><p class="muted">${e(KIT.say(err.message))}</p></div>`; });
  if (!f?.busy) PT.deeds(at(a, '.dd'), s, [{ k: 'send', t: 'Send', draw: (el) => sendInsc(el, s, me, i, w) }]);
  return true;
}
function sendInsc(el, s, me, i, w) {
  const d = PT.draft(s, 'send', i.id), c = me.chain, t = called(i, w);
  el.innerHTML = '<div class="tf"></div><div class="ft"></div>';
  let ft = null;
  const to = PT.to(at(el, '.tf'), { id: 'dito', net: c, mode: 'ord', self: me.addr, d, changed: () => ft?.changed(), next: () => ft.go() });
  ft = PT.foot(at(el, '.ft'), { id: 'digo', net: c, d, by: me.who, it: 'It arrives', button: () => { const r = to.target(); return `Send ${t}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async (still) => {
      const r = await to.need(still);
      return { steps: [{ move: { id: i.id, to: r.address, at: i.satpoint } }], what: `Send ${t}?`, log: { kind: 'insc', text: `Send ${w.t ? `${t} (${no(i)})` : `inscription ${t}`}`, item: `insc ${i.id}`, goes: true, ...PT.toLog(r) },
        lines: (p) => [...(w.t ? [['Inscription', no(i)]] : []), PT.toLine(r), ...(w.note && !w.used ? [['Note', w.note]] : []), ['Coins along', coins(me, p.built[0].value)]],
        warn: (p) => [...PT.toWarn(r), w.used ? w.note : '', p.built[0].others?.length ? `This coin carries ${many(p.built[0].others.length, 'more inscription')}: all of them go to the recipient.` : ''] };
    }, sent: () => { delete s.d.send; F.redraw('insc', 'tok', 'names', 'packs'); } });
}

/** Was getippter Text ist: eine Webseite und eine Zeichnung erkennt man an ihrem Anfang */
const typeOf = (t) => (/^\s*(<!doctype html|<html[\s>])/i.test(t) ? 'text/html;charset=utf-8' : /^\s*(<\?xml[^>]*>\s*)?<svg[\s>]/i.test(t) ? 'image/svg+xml' : TEXT);
/** Eine neue Inschrift: ein Feld, Text oder Datei; darunter steht, wie es spaeter aussieht */
function newInsc(a, s, me) {
  const d = PT.draft(s, 'new');
  a.innerHTML = `${PT.head('New inscription')}<div class="tf"></div><div class="pf"></div><div class="pv" data-still></div>${PT.extra('<div class="ct"></div>', !!d.type)}<div class="ft"></div>`;
  let ft = null, ct = null, timer = 0;
  const typed = () => !!(d.text || '').trim(), found = () => (d.file ? d.file.mime : typeOf(d.text || '')), type = () => (d.type || '').trim() || found(), pv = at(a, '.pv');
  const show = () => {
    at(a, '.tf').classList.toggle('hidden', !!d.file); at(a, '.pf').classList.toggle('hidden', !d.file && typed());
    if (ct) ct.input.placeholder = found();
    clearTimeout(timer);
    if (d.file || !typed()) { pv.innerHTML = ''; return; }
    timer = setTimeout(() => { pv.innerHTML = '<p class="muted small">It will look like this:</p><div></div>'; PT.view(at(pv, 'div'), { mime: type(), data: enc(d.text) }).catch(() => {}); }, 300);
  };
  const changed = () => { show(); ft?.changed(); };
  PT.field(at(a, '.tf'), { id: 'dntext', label: 'Write something', rows: 5, hint: 'A text, or the code of a web page or an SVG drawing', attrs: 'spellcheck="false"', d, f: 'text', changed, check: (t) => (enc(t).length > MAX_FILE ? `Too long: at most ${PT.size(MAX_FILE)}.` : '') });
  PT.picture(at(a, '.pf'), { id: 'dnfile', d, f: 'file', title: 'Or drop a file here', max: MAX_FILE, many: true, changed });
  ct = PT.field(at(a, '.ct'), { id: 'dntype', label: 'Content type', hint: found(), d, f: 'type', changed, note: 'It is recognised by itself. Change it only if you know why.' });
  show();
  ft = PT.foot(at(a, '.ft'), { id: 'dngo', net: me.chain, d, by: me.who, it: 'It is there', button: () => (d.file ? `Inscribe ${PT.short(d.file.name)}` : 'Inscribe'),
    make: async (still) => {
      if (!d.file && !typed()) { if (still) return null; throw new Error('Write something or choose a file first.'); }
      const data = d.file ? d.file.data : enc(d.text), ctype = type(), kind = kindOf(ctype), name = d.file ? d.file.name : `“${d.text.trim().replace(/\s+/g, ' ').slice(0, 24)}${d.text.trim().length > 24 ? '…' : ''}”`;
      if (data.length > MAX_FILE) throw new Error(`Too large: at most ${PT.size(MAX_FILE)}.`);
      return { steps: [{ insc: { ctype, data } }], what: `Inscribe ${name}?`, ok: 'Inscribe it', lines: [['What', `${kind}, ${PT.size(data.length)}`], ['Goes to', 'your own address: it is yours']], details: [['Type', ctype]],
        log: { kind: 'insc', text: `Inscribe ${name}`, item: 'insc new', fresh: name } };
    }, sent: () => { Object.assign(d, { text: '', file: null, type: '', fee: '' }); F.redraw('insc'); } });
  return true;
}

// ------------------------------------------------------------------ Tokens: LTC-20 / BRC-20, Texte mit einer Regel dahinter
const held = (d) => (d.tokens || []).filter((t) => t.total_balance !== '0' || t.balance !== '0');
const decOf = (t) => Number(t?.ticker_decimals ?? 18), scale = (dec) => 10n ** BigInt(18 - dec);
const tickInfo = (me, tick) => ask('check', { chain: me.chain, kind: 'ticker', key: tick }).then((r) => (r.exists ? r.ticker : null));
const same = (x, y) => String(x).toLowerCase() === String(y).toLowerCase();
/** Wer darf minten, und wie viel hoechstens auf einmal -> {most: BigInt (18 Stellen), left, limit, parent, why: warum es nicht geht} */
function mintable(me, t) {
  const left = BigInt(t.remaining_supply ?? '0'), limit = t.limit_per_mint == null ? null : BigInt(t.limit_per_mint), self = String(t.is_self_mint) === 'true', id = String(t.deploy_inscription_id || '');
  const r = { left, limit, most: limit !== null && limit < left ? limit : left, parent: self ? id : null };
  if (left <= 0n) return { ...r, why: 'Everything of it is minted.' };
  if (self && !/^[0-9a-f]{64}i0$/.test(id)) return { ...r, why: 'The index names no inscription that may mint it.' };
  if (self && !me.data?.inscriptions?.some((i) => i.id === id)) return { ...r, why: 'Only whoever holds the inscription that created it can mint it.' };
  return r;
}
async function tokens(v, a) {
  const me = here(), s = spot('tok'), d = await load(me), own = held(d), name = d.token_name || 'Tokens';
  const left = (t) => { const n = BigInt(t.available_balance || '0') - flying(me, `o20 ${t.tick}`); return n > 0n ? n : 0n; }, wait = (t) => BigInt(t.balance || '0') - BigInt(t.available_balance || '0');
  const open = (d.transfers || []).map((x) => ({ x, i: (d.inscriptions || []).find((i) => i.id === x.inscription_id) })).filter(({ i }) => i);
  v.innerHTML = `${hint(d)}<h2>Your ${e(name)} tokens</h2><div class="plist">${PT.plus('New ticker', 'or mint one that exists')}${coming(me, 'o20 ').filter((w) => !own.some((t) => same(w.item, `o20 ${t.tick}`))).map((w) => PT.coming(w.title)).join('')}
    ${own.map((t) => PT.row({ key: t.tick, title: t.tick, num: text18(left(t)), sub: fate(me, `o20 ${t.tick}`)?.busy ? '<span class="going">on its way …</span>' : '', note: wait(t) > 0n ? `${e(text18(wait(t)))} ready to send` : '', side: PT.arrow(href(`token/${encodeURIComponent(t.tick)}`)) })).join('')}</div>
    ${open.length ? `<h2>Ready to send</h2><div class="plist">${open.map(({ x, i }) => PT.row({ key: `transfer ${i.id}`, title: `${text18(x.amount)} ${x.tick}`, sub: fate(me, `insc ${i.id}`)?.busy ? GOING : 'Step 2 of 2: send', side: PT.arrow(href(`inscription/${i.id}`)) })).join('')}</div>` : ''}${RESCUE}`;
  wire(v, me);
  return PT.picks(v, a, s, (k, info) => {
    if (!k) return newTicker(a, s, me);
    if (k.startsWith('transfer ')) return one(a, s, me, d, k.slice(9));
    const t = own.find((x) => same(x.tick, k)), f = fate(me, `o20 ${k}`);
    if (!t && !info) return PT.gone(a, me.chain, f, k) || PT.lost(a, s, k, k, `There is no token ${k} on ${ST.nameOf(me.chain)}.`);
    const n = t ? left(t) : 0n, m = info ? mintable(me, info) : null, dec = decOf(t || info), prog = t?.prog_balance && t.prog_balance !== '0' ? t.prog_balance : '';
    a.innerHTML = `${PT.head(t?.tick || k, name)}<p class="much"><b>${e(text18(n))}</b> <span class="muted">to use${t && wait(t) > 0n ? ` · ${e(text18(wait(t)))} ready to send` : ''}${prog ? ` · ${e(text18(prog))} in BRC2.0` : ''}</span></p>${f?.busy ? PT.fateLine(me.chain, f) : ''}<div class="dd"></div>
      ${info ? PT.extra(`<div class="kv"><b>Left to mint</b><span>${e(text18(m.left))}</span><b>Per mint</b><span>${m.limit === null ? 'no limit' : `at most ${e(text18(m.limit))}`}</span><b>Decimals</b><span>${dec}</span>${m.parent ? '<b>Who mints</b><span>only whoever holds its first inscription</span>' : ''}</div><p class="small">${xa(`token/${encodeURIComponent(k)}`, 'Look at it in the explorer')}</p>`, false, 'Details') : ''}`;
    PT.deeds(at(a, '.dd'), s, [n > 0n && { k: 'send', t: 'Send', draw: (el) => sendTok(el, s, me, t, n, dec) }, m && !m.why && { k: 'mint', t: 'Mint', draw: (el) => mintTok(el, s, me, info, m) }]);
    if (!t && m?.why) at(a, '.dd').innerHTML = `<p class="muted small">You have none of it. ${e(m.why)}</p>`;
    return true;
  }, (k) => (k.startsWith('transfer ') ? Promise.resolve(null) : tickInfo(me, k)));
}
/** Verschicken: die Menge einschreiben und diese Inschrift gleich weitergeben; eine Karte, ein Block (C8) */
function sendTok(el, s, me, t, left, dec) {
  const d = PT.draft(s, 'send', t.tick), c = me.chain, tick = t.tick;
  el.innerHTML = '<div class="af"></div><div class="tf"></div><div class="ft"></div>';
  let ft = null;
  const changed = () => ft?.changed(), am = PT.amount(at(el, '.af'), { id: 'dtam', unit: tick, have: left / scale(dec), dec, units: units(dec), d, changed, next: () => to.input.focus() });
  const to = PT.to(at(el, '.tf'), { id: 'dtto', net: c, mode: 'ord', self: me.addr, d, changed, next: () => ft.go() }), much = () => { try { return `${PT.fmt(am.value(), dec)} ${tick}`; } catch { return tick; } };
  ft = PT.foot(at(el, '.ft'), { id: 'dtgo', net: c, d, by: me.who, it: 'They arrive', button: () => { const r = to.target(); return `Send ${much()}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async (still) => {
      const n = am.value(), r = await to.need(still), text = S.tokenText(c, 'transfer', { tick, amt: MB.amount(n, dec), dec });
      return { steps: [{ id: 't', insc: { ctype: TEXT, data: enc(text) } }, { move: { id: ST.ref('t'), to: r.address } }], what: `Send ${PT.fmt(n, dec)} ${tick}?`, lines: [PT.toLine(r), ['How', 'the amount is written into an inscription, which then goes to the recipient']], warn: PT.toWarn(r),
        log: { kind: 'token', text: `Send ${PT.fmt(n, dec)} ${tick}`, item: `o20 ${tick}`, qty: String(n * scale(dec)), goes: true, ...PT.toLog(r) } };
    }, sent: () => { delete s.d.send; F.redraw('tok', 'insc'); } });
}
/** `t`: der Ticker, wie der Index ihn kennt */
function mintTok(el, s, me, t, m, sent = null) {
  const tick = t.original_tick || t.tick, d = PT.draft(s, 'mint', tick), c = me.chain, dec = decOf(t), most = m.most / scale(dec);
  d.amount ??= MB.amount(most, dec);
  el.innerHTML = '<div class="af"></div><div class="ft"></div>';
  let ft = null;
  const am = PT.amount(at(el, '.af'), { id: 'dtmi', label: m.limit === null ? 'Amount' : `Amount, at most ${PT.fmt(most, dec)} per mint`, unit: tick, dec, units: units(dec), d, changed: () => ft?.changed(), next: () => ft.go() });
  ft = PT.foot(at(el, '.ft'), { id: 'dtmgo', net: c, d, by: me.who, it: 'They are yours', button: () => { try { return `Mint ${PT.fmt(am.value(), dec)} ${tick}`; } catch { return `Mint ${tick}`; } },
    make: async () => {
      const n = am.value();
      if (n > most) throw new Error(m.limit !== null && m.limit <= m.left ? `At most ${PT.fmt(most, dec)} ${tick} per mint.` : `Only ${PT.fmt(most, dec)} ${tick} are left to mint.`);
      const text = S.tokenText(c, 'mint', { tick, amt: MB.amount(n, dec), dec });
      return { steps: [{ insc: { ctype: TEXT, data: enc(text), ...(m.parent ? { parent: m.parent } : {}) } }], what: `Mint ${PT.fmt(n, dec)} ${tick}?`, ok: 'Mint it', lines: [['Left to mint', `${text18(m.left)} ${tick}`], ...(m.parent ? [['Its first inscription', 'goes along and comes straight back to you']] : [])],
        log: { kind: 'token', text: `Mint ${PT.fmt(n, dec)} ${tick}`, item: `o20 ${tick}`, fresh: tick } };
    }, sent: () => { delete s.d.mint; sent?.(); F.redraw('tok', 'insc'); } });
  return ft;
}
/** Ein Feld mit einer Zahl darin; .read(): sie als Text mit Punkt, leer -> '' */
function number(el, o) { const x = PT.field(el, { attrs: 'inputmode="decimal"', ...o }); KIT.numLine(x.input, o.of || ''); return { ...x, read: () => KIT.read(x.input) }; }
/** Ein neuer Ticker; gibt es ihn schon, kann man ihn hier minten */
function newTicker(a, s, me) {
  const d = PT.draft(s, 'new'), c = me.chain, btc = c === 'btctest', len = (t) => enc(t).length;
  a.innerHTML = `${PT.head('New ticker')}<div class="nf"></div><div class="rest"></div>`;
  let ft = null, info = null, is = null;
  const el = at(a, '.rest');
  const nf = PT.field(at(a, '.nf'), { id: 'dntick', label: 'Ticker', hint: 'e.g. gold', d, f: 'tick', attrs: 'maxlength="5"', empty: 'It needs a ticker.', changed: () => ft?.changed(), next: () => at(el, 'input')?.focus(), note: btc ? '4 letters or digits. One that exists you can mint here.' : '4 letters or digits; with 5 only you can mint it. One that exists you can mint here.',
    check: async (t) => {
      if (btc ? len(t) !== 4 : len(t) < 4 || len(t) > 5) return btc ? 'A ticker has 4 letters here.' : 'A ticker has 4 letters, or 5.';
      if (/["\\\0\s]/.test(t)) return 'This ticker cannot be used.';
      info = await tickInfo(me, t);
      return info ? { ok: `${info.original_tick || t} exists. ${mintable(me, info).why || 'You can mint it.'}` } : { ok: `${t} is free ✓` };
    }, checked: (t, r) => { if (typeof r === 'object') rest(); } });
  function rest() {
    const now = info ? `mint ${info.tick || info.original_tick}` : 'new';
    if (now === is) { ft?.changed(); return; }
    is = now; el.innerHTML = ''; ft = null;
    if (!info) return deploy();
    const m = mintable(me, info);
    if (!m.why) ft = mintTok(el, s, me, info, m, () => { d.tick = ''; });
    KIT.remember(el);
  }
  function deploy() {
    el.innerHTML = `<div class="q1"></div><div class="q2"></div>${PT.extra('<div class="q3"></div>', !!d.dec)}<div class="ft"></div>`;
    const changed = () => ft?.changed(), of = () => nf.value();
    const max = number(at(el, '.q1'), { id: 'dnmax', label: 'How many in all', hint: 'e.g. 21000000', d, f: 'max', of, changed, empty: 'How many can there ever be?', next: () => lim.input.focus() });
    const lim = number(at(el, '.q2'), { id: 'dnlim', label: 'At most per mint', hint: 'empty = no limit', d, f: 'lim', of, changed, next: () => ft.go() });
    const dec = number(at(el, '.q3'), { id: 'dndec', label: 'Decimals', hint: '18', d, f: 'dec', attrs: 'inputmode="numeric" maxlength="2"', changed });
    ft = PT.foot(at(el, '.ft'), { id: 'dntgo', net: c, d, by: me.who, it: 'It is there', button: () => `Create ${nf.value() || 'it'}`,
      make: async (still) => {
        const tick = await nf.good(still);
        if (info) return null;   // inzwischen vergeben: das Formular ist schon das andere
        await max.good(still);
        const self = !btc && len(tick) === 5, f = { max: max.read(), lim: lim.read(), dec: dec.read() }, text = S.tokenText(c, 'deploy', { tick, ...f });
        return { steps: [{ insc: { ctype: TEXT, data: enc(text) } }], what: `Create ${tick}?`, ok: 'Create it', lines: [['In all', f.max === '0' ? 'no limit' : `${KIT.fmt(f.max)} ${tick}`], ['Per mint', f.lim ? `at most ${KIT.fmt(f.lim)}` : 'no limit'], ['Who mints', self ? 'only you: whoever holds this inscription' : 'everyone'], ...(f.dec ? [['Decimals', f.dec]] : [])],
          log: { kind: 'token', text: `Create ${tick}`, item: `o20 ${tick}`, fresh: tick } };
      }, sent: () => { delete s.d.new; F.redraw('tok', 'insc'); } });
  }
  rest();
  return true;
}

// ------------------------------------------------------------------ Runes
/** Eine Transaktion, wie steps.js sie haben will */
const single = (o, g, more = {}) => { const txid = g.txid || KIT.txidOf(g.hex); return { id: txid, ...more, txs: [{ offer: o.offer, hex: g.hex, txid, tx: o.tx, path: '/api/ord/send', size: g.vsize }] }; };
const ALONE = { later: 'This goes out on its own.' };   // die Box baut diese nur aus Coins, die schon da sind
async function runeMint(s, { net, k, rate, after }) {
  if (after.length) return ALONE;
  const { id } = s.req, o = await ask('rune_mint', { chain: net, address: k.addr, rune: id, rate });
  if (o.id !== id) throw new Error('The box offered another rune – nothing signed.');
  return single(o, S.checkMint(o, k, id), { keep: o.postage });
}
async function runeSend(s, { net, k, rate, after }) {
  if (after.length) return ALONE;
  const { id, amount, units: n, to, held: h } = s.req, o = await ask('rune_send', { chain: net, address: k.addr, rune: id, amount, to, rate });
  if (o.id !== id || o.amount !== String(n)) throw new Error('The box offered another rune or amount – nothing signed.');
  return single(o, S.checkRuneSend(o, k, k.c, id, n, to, new Set(h)), { keep: o.rest ? o.postage : 0, along: o.postage, kept: o.kept });
}
const runeInfo = (me, key) => ask('check', { chain: me.chain, kind: 'rune', key });
const digits = new Map();   // "Kette Rune" -> ihre Nachkommastellen (aendern sich nie), sobald sie einmal angesehen wurde
const symbolOf = (x) => (x && x !== '\u0000' ? x : ''), divOf = (r) => Number(r?.entry?.divisibility || 0);
/** Was ein Mint bringt und wie viele noch gehen */
const portion = (r) => { const t = r.entry?.terms; return t ? { n: BigInt(t.amount || 0), left: BigInt(t.cap || 0) - BigInt(r.entry.mints || 0) } : null; };

async function runes(v, a) {
  const me = here(), s = spot('runes'), c = me.chain, [d, et] = await Promise.all([load(me), ask('etchings', { chain: c }).catch(() => null)]), pics = d.rune_pictures || {};
  const own = (d.runes || []).map(([name, amount, symbol]) => ({ name, amount: String(amount), symbol: symbolOf(symbol), pic: pics[name] || '' }));
  // selbst angelegte ohne Guthaben (C18): ihre Inschrift nennt sie
  for (const i of d.inscriptions || []) if (i.rune && !own.some((r) => r.name === i.rune)) own.push({ name: i.rune, amount: '0', symbol: '', pic: i.id, made: true });
  const etchings = et?.etchings || [], key = (x) => `etch ${x.id}`;
  v.innerHTML = `${hint(d)}<h2>Your runes</h2><div class="plist">${PT.plus('New rune', 'or mint one that exists')}
    ${etchings.map((x) => PT.row({ key: key(x), title: x.form?.rune || '?', thumb: x.form?.picture || '', sub: e(etchState(me, x, et.needed).text), note: 'not finished' })).join('')}
    ${coming(me, 'rune ').filter((w) => !own.some((r) => w.item === `rune ${r.name}`)).map((w) => PT.coming(w.title)).join('')}
    ${own.map((r) => PT.row({ key: r.name, title: r.name, num: `${KIT.fmt(left(r))}${r.symbol ? ` ${r.symbol}` : ''}`, thumb: r.pic, sub: fate(me, `rune ${r.name}`)?.busy ? '<span class="going">on its way …</span>' : r.made ? 'created by you' : '', side: PT.arrow(href(`rune/${encodeURIComponent(r.name)}`)) })).join('')}</div>${RESCUE}`;
  // die Anzeige ohne das, was gerade weggeht; genau gerechnet wird rechts, wo die Stellen der Rune bekannt sind
  function left(r) { const q = fate(me, `rune ${r.name}`), div = digits.get(`${c} ${r.name}`); return q?.busy && q.goes && div != null ? MB.amount(freeOf(me, r, div), div) : r.amount; }
  wire(v, me);
  PT.thumbs(v, `ord ${c}`, thumbOf(me));
  return PT.picks(v, a, s, (k, info) => {
    if (!k) return newRune(a, s, me, etchings.map((x) => x.form?.rune).filter(Boolean));
    if (k.startsWith('etch ')) { const x = etchings.find((y) => key(y) === k); return x ? finishEtch(a, s, me, x, et.needed) : false; }
    const r = own.find((x) => x.name === k), f = fate(me, `rune ${k}`);
    if (!info || (!r && f?.goes)) return PT.gone(a, c, f, k) || PT.lost(a, s, k, k, `There is no rune ${k} on ${ST.nameOf(c)}.`);
    const div = divOf(info), n = r ? freeOf(me, r, div) : 0n, p = portion(info), y = info.entry || {}, sym = symbolOf(y.symbol);
    a.innerHTML = `${PT.head(k, sym)}${r?.pic ? '<div class="shot sm"></div>' : ''}<p class="much"><b>${e(PT.fmt(n, div))}</b> <span class="muted">${e(k)}</span></p>${f?.busy ? PT.fateLine(c, f) : ''}<div class="dd"></div>
      ${PT.extra(`<div class="kv"><b>In all so far</b><span>${e(PT.fmt(BigInt(y.premine || 0) + (p ? p.n * BigInt(y.mints || 0) : 0n) - BigInt(y.burned || 0), div))}</span><b>Minting</b><span>${p ? `${e(PT.fmt(p.n, div))} each, ${e(KIT.fmt(p.left))} left` : 'closed: there will be no more'}</span><b>Decimals</b><span>${div}</span><b>Since</b><span>block ${e(KIT.fmt(y.block))}</span><b>ID</b><span>${e(info.id)}</span></div><p class="small">${xa(`rune/${encodeURIComponent(k)}`, 'Look at it in the explorer')}</p>`, false, 'Details')}`;
    if (r?.pic) { const i = d.inscriptions?.find((x) => x.id === r.pic); showPic(at(a, '.shot'), me, r.pic, i).catch(() => {}); }
    PT.deeds(at(a, '.dd'), s, [n > 0n && { k: 'send', t: 'Send', draw: (el) => sendRune(el, s, me, k, info, n) }, info.mintable && { k: 'mint', t: 'Mint', draw: (el) => { mintRune(el, s, me, k, info); } }]);
    if (!r && !info.mintable) at(a, '.dd').innerHTML = '<p class="muted small">You have none of it, and it cannot be minted right now.</p>';
    return true;
  }, (k) => (k.startsWith('etch ') ? Promise.resolve(null) : runeInfo(me, k).then((x) => { digits.set(`${c} ${k}`, divOf(x)); return x; })));
}
const freeOf = (me, r, div) => { const n = (r.amount === '0' ? 0n : S.runeUnits(r.amount, div)) - flying(me, `rune ${r.name}`); return n > 0n ? n : 0n; };
async function showPic(el, me, id, i) {
  const c = i || await content(me.chain, id);
  return PT.view(el, { mime: c.content_type, size: c.content_length ?? c.size ?? 0, url: `/content/${id}` });
}
function sendRune(el, s, me, name, info, left) {
  const d = PT.draft(s, 'send', name), c = me.chain, div = divOf(info);
  el.innerHTML = '<div class="af"></div><div class="tf"></div><div class="ft"></div>';
  let ft = null;
  const changed = () => ft?.changed(), am = PT.amount(at(el, '.af'), { id: 'dram', unit: symbolOf(info.entry?.symbol) || '', have: left, dec: div, units: units(div), d, changed, next: () => to.input.focus() });
  const to = PT.to(at(el, '.tf'), { id: 'drto', net: c, mode: 'ord', self: me.addr, d, changed, next: () => ft.go() }), much = () => { try { return `${PT.fmt(am.value(), div)} ${name}`; } catch { return name; } };
  ft = PT.foot(at(el, '.ft'), { id: 'drgo', net: c, d, by: me.who, it: 'They arrive', button: () => { const r = to.target(); return `Send ${much()}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async (still) => {
      const n = am.value(), r = await to.need(still), coinsOf = (await load(me, 60e3)).inscriptions || [];
      return { steps: [{ do: 'runesend', req: { id: info.id, amount: MB.amount(n, div), units: n, to: r.address, held: coinsOf.map((i) => String(i.satpoint).split(':').slice(0, 2).join(':')) } }], what: `Send ${PT.fmt(n, div)} ${name}?`, warn: PT.toWarn(r),
        lines: (p) => [PT.toLine(r), ['Coins along', coins(me, p.built[0].along)], ...(p.built[0].kept ? [['Stays with you', `${many(p.built[0].kept, 'inscription')} on the same coin`]] : [])],
        log: { kind: 'token', text: `Send ${PT.fmt(n, div)} ${name}`, item: `rune ${name}`, qty: String(n), goes: true, ...PT.toLog(r) } };
    }, sent: () => { delete s.d.send; F.redraw('runes'); } });
}
function mintRune(el, s, me, name, info, sent = null) {
  const d = PT.draft(s, 'mint', name), div = divOf(info), p = portion(info), n = PT.fmt(p.n, div);
  el.innerHTML = `<p>1 portion = <b>${e(n)}</b> ${e(symbolOf(info.entry?.symbol) || name)} <span class="muted">· ${e(KIT.fmt(p.left))} left</span></p><div class="ft"></div>`;
  return PT.foot(at(el, '.ft'), { id: 'drmgo', net: me.chain, d, by: me.who, it: 'They are yours', button: () => `Mint ${n} ${name}`,
    make: async () => ({ steps: [{ do: 'runemint', req: { id: info.id } }], what: `Mint ${n} ${name}?`, ok: 'Mint it', lines: [['Left', `${KIT.fmt(p.left)} portions`]], log: { kind: 'token', text: `Mint ${n} ${name}`, item: `rune ${name}`, fresh: name } }),
    sent: () => { delete s.d.mint; sent?.(); F.redraw('runes'); } });
}

/** "my rune" -> MY•RUNE */
const spaced = (t) => String(t || '').trim().toUpperCase().replace(/[\s.•]+/g, '•');
/** Eine neue Rune: ihr Name, dann fest oder zum Minten offen; gibt es sie schon, kann man sie hier minten */
function newRune(a, s, me, half) {
  const d = PT.draft(s, 'new');
  a.innerHTML = `${PT.head('New rune')}<div class="nf"></div><div class="rest"></div>`;
  let ft = null, info = null, is = null;
  const el = at(a, '.rest');
  const nf = PT.field(at(a, '.nf'), { id: 'dnrune', label: 'Name', hint: 'e.g. MY OWN RUNE', d, f: 'name', upper: true, empty: 'It needs a name.', note: 'Letters A–Z. One that exists you can mint here.', changed: () => ft?.changed(), next: () => at(el, 'input')?.focus(),
    check: async (t) => {
      const plan = S.etchPlan({ rune: spaced(t), premine: '1' }), bare = (x) => x.replace(/•/g, '');
      if (half.some((x) => bare(spaced(x)) === bare(plan.spaced))) { info = null; return 'You are creating this one already: it is in your list, not finished yet.'; }
      try { info = await runeInfo(me, plan.spaced); } catch (err) { if (!/no rune/i.test(`${err.message} ${err.raw || ''}`)) throw err; info = null; }
      return { ok: info ? `${info.entry?.spaced_rune || plan.spaced} exists. ${info.mintable ? 'You can mint it.' : 'It cannot be minted.'}` : `${plan.spaced} is free ✓` };
    }, checked: (t, r) => { if (typeof r === 'object') rest(); } });
  function rest() {
    const now = info ? `mint ${info.id}` : 'new';
    if (now === is) { ft?.changed(); return; }
    is = now; el.innerHTML = ''; ft = null;
    if (!info) form(); else if (info.mintable) ft = mintRune(el, s, me, info.entry?.spaced_rune || info.id, info, () => { d.name = ''; });
    KIT.remember(el);
  }
  function form() {
    const open = d.kind === 'open';
    el.innerHTML = `${PT.chips([['', 'Fixed supply'], ['open', 'Open mint']], open ? 'open' : '')}<div class="q1"></div><div class="q2"></div>${PT.extra('<div class="q3"></div><div class="q4"></div><div class="q5"></div><div class="q6"></div>', !!(d.dec || d.symbol || d.pic || (open && d.pre)))}<div class="ft"></div>`;
    PT.onChip(el, (k) => { d.kind = k; form(); ft.changed(); });
    const changed = () => ft?.changed(), of = () => (d.symbol || '').trim(), go = () => ft.go();
    const most = open ? null : number(at(el, '.q1'), { id: 'dnall', label: 'How many', hint: 'e.g. 1000000', d, f: 'all', of, changed, empty: 'How many will there be?', next: go, note: 'You get all of them. There will never be more.' });
    const per = open ? number(at(el, '.q1'), { id: 'dnper', label: 'Each mint gives', hint: 'e.g. 1000', d, f: 'per', of, changed, empty: 'How much does one mint give?', next: () => cap.input.focus() }) : null;
    const cap = open ? number(at(el, '.q2'), { id: 'dncap', label: 'How many mints', hint: 'e.g. 21000', d, f: 'cap', changed, empty: 'How often can it be minted?', next: go, note: 'Everyone can mint it until then.' }) : null;
    const dec = number(at(el, '.q3'), { id: 'dnrdec', label: 'Decimals', hint: '0', d, f: 'dec', attrs: 'inputmode="numeric" maxlength="2"', changed });
    const sym = PT.field(at(el, '.q4'), { id: 'dnsym', label: 'Symbol', hint: 'one character', d, f: 'symbol', attrs: 'maxlength="2"', changed, check: (t) => ([...t].length > 1 ? 'One character.' : '') });
    const first = open ? number(at(el, '.q5'), { id: 'dnpre', label: 'For you at the start', hint: '0', d, f: 'pre', of, changed }) : null;
    // Bilder nur auf tLTC (Nutzer 2026-12-20); in die Rune kommt nur die Nummer einer Inschrift, die es schon gibt
    if (me.chain === 'ltctest') PT.picture(at(el, '.q6'), { id: 'dnpic', d, f: 'pic', label: 'Picture', file: false, only: 'image', changed, note: 'Without one it shows its name.', mine: async () => (await load(me, 60e3)).inscriptions.filter((i) => !i.delegate && /^image\//.test(i.content_type || '')).map((i) => ({ id: i.id, name: no(i), mime: i.content_type, pic: `/content/${i.id}`, url: `/content/${i.id}` })), typed: (id) => picked(me, id) });
    ft = PT.foot(at(el, '.ft'), { id: 'dnrgo', net: me.chain, d, by: me.who, it: 'Its first part is in a block', button: () => `Create ${spaced(d.name) || 'it'}`,
      make: async (still) => {
        const name = spaced(await nf.good(still));
        if (info) return null;
        for (const x of [most, per, cap, sym]) if (x) await x.good(still);
        const f = { rune: name, divisibility: dec.read() || '0', symbol: sym.value(), premine: open ? first.read() : most.read(), amount: open ? per.read() : '', cap: open ? cap.read() : '', ...(d.pic ? { picture: d.pic.id } : {}) }, plan = S.etchPlan(f), u = f.symbol ? ` ${f.symbol}` : '';
        return { steps: [{ do: 'etch', req: f }], what: `Create ${plan.spaced}?`, ok: 'Create it', group: (p) => p.built[0].group,
          lines: [...(f.premine && f.premine !== '0' ? [['For you', `${KIT.fmt(f.premine)}${u}`]] : []), ['Minting', open ? `${KIT.fmt(f.amount)}${u} each, ${KIT.fmt(f.cap)} times, by everyone` : 'none: there will never be more'], ...(d.pic ? [['Picture', d.pic.name]] : []), ['How', 'two parts: the second follows by itself after 6 blocks, while you are signed in here']],
          log: { kind: 'token', text: `Create ${plan.spaced}`, item: `rune ${plan.spaced}` } };
      }, sent: (r) => { presign(r.id); delete s.d.new; F.redraw('runes'); } });
  }
  rest();
  return true;
}
/** Eine getippte Nummer: gibt es diese Inschrift hier, und ist sie ein Bild? */
async function picked(me, id) {
  if (!S.PIC_ID.test(id)) throw new Error('The number of an inscription has 64 characters, then i and a number.');
  const c = await content(me.chain, id).catch((err) => { throw new Error(/no such/.test(`${err.message} ${err.raw || ''}`) ? `There is no such inscription on ${ST.nameOf(me.chain)}.` : err.message); });
  return { id, name: PT.short(id), mime: c.content_type || '', url: `/content/${id}`, size: c.size };
}

// ------------------------------------------------------------------ Rune anlegen: der zweite Teil liegt schon unterschrieben (nur in diesem Browser)
// With the commit the page also signs the reveal, locked by BIP68 to 5 blocks (as ord: it can not get into a block before
// the commit has 6 confirmations). It waits in the notifications (encrypted with a key from the words); while this
// account is unlocked in a tab, the page sends it itself once the box says the commit is old enough - and only if the
// box offers exactly this transaction (same txid). The box never holds it and never sends it on its own.
const REVEAL_SEQ = 5, pre = new Map();   // Commit -> was sein zweiter Teil braucht; nur zwischen Karte und Meldung
const revealId = (chain, commit) => `reveal:${chain}:${commit}`;
async function etch(s, { net, by, k, rate, after }) {
  if (after.length) return ALONE;
  const form = s.req, plan = S.etchPlan(form), o = await ask('etch', { chain: net, address: k.addr, x: k.x, ...form, rate });
  if (o.phase === 'wait') throw new Error(`The first part of ${plan.spaced} is out already: ${o.confirmations} of 6 blocks. It is in your list of runes.`);
  const g = S.checkEtch(o, k, plan);
  if (o.phase !== 'commit') return single(o, g, { keep: o.postage, commit: o.tx.inputs[0].txid, group: `etch ${o.tx.inputs[0].txid}` });
  const got = single(o, g, { keep: o.postage, own: [o.commit_script], extra: o.tx.outputs[0].value - o.postage });   // die Gebuehr des zweiten Teils liegt im Commit bereit
  if (pre.size > 20) pre.delete(pre.keys().next().value);
  pre.set(got.id, { net, by, form, plan, rate, value: o.tx.outputs[0].value, postage: o.postage });
  return { ...got, group: `etch ${got.id}` };
}
function presign(commit) {
  const x = pre.get(commit);
  pre.clear();
  if (!x || !X.note?.ready()) return;
  try {
    const k = ST.keysOf(x.net, x.by), tx = { version: 2, locktime: 0, inputs: [{ txid: commit, vout: 0, sequence: REVEAL_SEQ, amount: x.value }], outputs: [{ value: x.postage, script: k.segScript }, { value: 0, script: x.plan.stone }] };
    const g = S.signReveal(k, T.commitFor(k.tap.priv, x.plan.ct, x.plan.body, x.plan.tags), tx);
    X.note.add({ id: revealId(x.net, commit), kind: 'wait', type: 'reveal', text: `${x.plan.spaced}: the second part follows by itself after 6 blocks`,
      data: { chain: x.net, rune: x.plan.spaced, commit, hex: g.hex, txid: g.txid, form: x.form, address: k.addr, n: x.by.n, x: k.x, rate: x.rate, state: 'pending' } });
  } catch (err) { X.toast(`The second part could not be signed in advance (${err.message}). “Finish” in your list of runes does it after 6 blocks.`, 'err'); }
}
function revealDone(chain, commit, txid, how) {
  const i = X.note?.get(revealId(chain, commit));
  if (i) X.note.update(i.id, { kind: 'ok', text: `${i.data.rune} is on its way`, data: { ...i.data, state: 'sent', sent: txid, how } });
}
/** Steht die fertige Rune schon im Block? */
const runeThere = (d) => { const f = d.state === 'sent' && X.fate(d.chain, `rune ${d.rune}`, { n: d.n || 0 }); return !!f && (f.txid !== d.sent || !f.busy); };
const REVEAL = {
  short(i) { const d = i.data; return runeThere(d) ? `${d.rune} is there` : d.state === 'pending' ? `${d.rune} · ${d.left != null ? `${many(d.left, 'block')} left` : 'waiting'}` : `${d.rune} · ${d.state}`; },
  html(i) {
    const d = i.data;
    let t;
    if (d.state === 'pending') t = `the second part is signed and goes out by itself when the first one is 6 blocks old${d.left != null ? ` (about ${d.left} more)` : ''}, while you are signed in here.${d.error ? ` <span class="msg err small">Last try: ${e(d.error)}</span>` : ''}`;
    else if (d.state === 'sent') { const u = X.txLink(d.chain, d.sent); t = `${runeThere(d) ? 'is there.' : `is out${d.how === 'hand' ? '' : ', by itself'}: the rune is there after the next block.`} ${u ? `<a href="${e(u)}" target="_blank" rel="noopener noreferrer">Look at it</a>` : ''}`; } else if (d.state === 'gone') t = 'its first part was used elsewhere (finished or brought back). Nothing was sent.';
    else t = e(d.error || d.state);
    return `<span class="nf-txt"><b>${e(d.rune)}</b> · ${t}</span>${d.state === 'pending' ? '<div class="nf-acts"><button type="button" class="alt" data-act="cancel">Do not send</button></div>' : ''}`;
  },
  act(i, a) { if (a === 'cancel') { X.note.remove(i.id); X.toast(`${i.data.rune}: the signed second part is gone. “Finish” in your list of runes still works.`); } },
  // × on a waiting one = do not send; "Close all" leaves waiting ones alone
  closing(i, all) { return !(all && i.data.state === 'pending'); },
  opened() { setTimeout(revealTick, 1500); },
};
/** Einer nach dem anderen und immer nur aus einem Tab dieses Browsers: sonst schickten zwei Tabs denselben Reveal */
let revealBusy = false;
function revealTick() {
  if (revealBusy || !X?.note?.ready() || !X.note.all('reveal').some((i) => i.data.state === 'pending')) return;
  revealBusy = true;
  const work = async (lock) => { if (lock !== null) for (const i of X.note.all('reveal')) if (i.data.state === 'pending') await revealOne(i); };
  (navigator.locks ? navigator.locks.request('arcade-reveal', { ifAvailable: true }, work) : work()).catch(() => {}).finally(() => { revealBusy = false; });
}
async function revealOne(i) {
  const d = i.data;
  try {
    const et = await ask('etchings', { chain: d.chain }), c = (et.etchings || []).find((x) => x.id === `${d.commit}:0`);
    if (!c) {
      if (Date.now() - i.t < 10 * 60_000) return;
      // der Commit ist ausgegeben: war es dieser Reveal (die Antwort beim Senden ging verloren) oder etwas anderes?
      const t = await X.api(`/api/txstate?chain=${encodeURIComponent(d.chain)}&txid=${d.txid}`);
      if (t.known) { revealDone(d.chain, d.commit, d.txid, 'auto'); return; }
      X.note.update(i.id, { kind: 'info', data: { ...d, state: 'gone' } });
      return;
    }
    if (c.name_taken) { X.note.update(i.id, { kind: 'err', data: { ...d, state: 'stopped', error: 'someone else created it in the meantime. Nothing was sent; your list of runes brings the coins back.' } }); return; }
    const left = Number(c.blocks_left ?? et.needed);
    if (c.state !== 'ready' || left > 0) { if (d.left !== left || d.error) X.note.update(i.id, { data: { ...d, left, error: '' } }); return; }
    const o = await ask('etch', { chain: d.chain, address: d.address, x: d.x, ...d.form, rate: d.rate });
    if (o.phase !== 'reveal') return;
    // exactly the signed transaction (txid covers inputs, sequence, outputs and so the fee)
    if (T.txid(S.revealTx(o.tx)) !== d.txid) {
      X.note.update(i.id, { kind: 'err', data: { ...d, state: 'stopped', error: 'this arcade offers another second part than the one you signed. Nothing was sent; “Finish” in your list of runes shows it to you.' } });
      return;
    }
    const r = await KIT.sendTx('/api/ord/send', { chain: d.chain, offer: o.offer, hex: d.hex }, { chain: d.chain, log: { n: d.n || 0, kind: 'token', group: `etch ${d.commit}`, text: `Create ${d.rune}`, item: `rune ${d.rune}`, fresh: d.rune } });
    revealDone(d.chain, d.commit, r.txid, 'auto');
    X.toast(`${d.rune}: the second part went out by itself. The rune is there after the next block.`);
    F.redraw('runes');
  } catch (err) { X.note.update(i.id, { data: { ...d, error: KIT.say(err.message) } }); }
}

// ---- angefangene, aus den Notizen der Box
/** Die Box merkt sich angefangene Commits je Anmeldung, also fuer alle Accounts zusammen. Jeder liegt auf dem Taproot-Schluessel dessen,
 *  der ihn begann, und nur der kann ihn fertigstellen oder zurueckholen -> dessen Nummer (0 = Account 1), null = keiner von den bekannten */
function ownerOf(me, c) {
  const a = X.all().find((x) => `5120${T.hex(T.tweak(T.xonly(ST.keysOf(me.chain, x).tap.priv).x, T.unhex(c.leaf)).x)}` === c.script);
  return a ? a.n : null;
}
const elsewhere = (n) => (n == null ? 'It belongs to another account of yours. Open it in the menu at the top first (“+ Add account”).' : `It belongs to Account ${n + 1}.`);
const openIt = (n) => (n == null ? '' : `<button type="button" class="alt" data-open="${n}">Open Account ${n + 1}</button>`);
const wireOpen = (el) => el.querySelectorAll('[data-open]').forEach((b) => { b.onclick = () => X.openAccount(Number(b.dataset.open)); });
/** Wie weit ist sie? -> {text, ready, mine, who} */
function etchState(me, x, needed) {
  const who = ownerOf(me, x), mine = who === me.who.n, left = Number(x.blocks_left ?? needed), auto = X.note?.get(revealId(me.chain, String(x.id).split(':')[0]))?.data?.state === 'pending', r = { who, mine, auto, ready: false };
  if (!mine) return { ...r, text: elsewhere(who) };
  if (x.name_taken) return { ...r, taken: true, text: 'someone else created it in the meantime' };
  if (x.state === 'unseen') return { ...r, text: 'this arcade does not see the first part right now; it can still arrive' };
  if (x.state !== 'ready') return { ...r, text: 'the first part waits for its block' };
  if (left > 0) return { ...r, text: `${Number(x.confirmations || 0)} of ${needed} blocks${auto ? ', then it finishes by itself' : ''}` };
  return { ...r, ready: true, text: auto ? 'finishes by itself in a moment' : 'ready: finish it' };
}
function finishEtch(a, s, me, x, needed) {
  const q = etchState(me, x, needed), f = x.form || {}, name = f.rune || '?', d = PT.draft(s, 'fin', x.id);
  a.innerHTML = `${PT.head(name, 'not finished')}<p class="msg ${q.ready ? 'ok' : q.taken ? 'err' : 'wait'}">${e(q.text[0].toUpperCase() + q.text.slice(1))}.</p>
    <div class="kv">${f.premine && f.premine !== '0' ? `<b>For you</b><span>${e(KIT.fmt(f.premine))}</span>` : ''}<b>Minting</b><span>${f.amount && f.amount !== '0' ? `${e(KIT.fmt(f.amount))} each, ${e(KIT.fmt(f.cap))} times` : 'none'}</span></div>
    ${q.mine ? '<div class="ft"></div>' : `<div class="row">${openIt(q.who)}</div>`}${q.mine && (q.taken || q.ready) ? '<p class="muted small"><button type="button" class="link" data-do="back">Bring the coins back instead</button></p><div class="bk"></div>' : ''}`;
  wireOpen(a);
  PT.does(a, { back: () => bringBack(me, at(a, '.bk'), [x.id]) });
  if (q.ready) PT.foot(at(a, '.ft'), { id: 'dfgo', net: me.chain, d, by: me.who, it: 'It is there', button: () => `Finish ${name}`, make: async () => ({ steps: [{ do: 'etch', req: f }], what: `Finish ${name}?`, ok: 'Finish it', lines: [['Its fee', 'was set aside with the first part']], group: (p) => p.built[0].group, log: { kind: 'token', text: `Create ${name}`, item: `rune ${name}`, fresh: name }, commit: String(x.id).split(':')[0] }),
    sent: (r, w) => { revealDone(me.chain, w.commit, r.txid, 'hand'); F.redraw('runes'); } });
  return true;
}

// ------------------------------------------------------------------ Names: Namen und Bloecke, der Erste bekommt sie
async function names(v, a) {
  const me = here(), s = spot('names'), d = await load(me), c = me.chain, ins = new Map((d.inscriptions || []).map((i, n) => [i.id, { i, n }]));
  const own = [...(d.maps || []).map((m) => ({ id: m.inscription_id, map: mapHeight(m), t: `${mapHeight(m) || '?'}${d.map_suffix || ''}` })), ...(d.names || []).map((n) => ({ id: n.inscription_id, t: nameText(n.name) || '?' }))]
    .sort((x, y) => (ins.get(x.id)?.n ?? 1e6) - (ins.get(y.id)?.n ?? 1e6) || x.t.localeCompare(y.t));
  v.innerHTML = `${hint(d)}<h2>Your names and blocks</h2><div class="plist">${PT.plus('New name or block', own.length ? '' : 'The first one gets it')}${coming(me, 'oname ').map((w) => PT.coming(w.title)).join('')}
    ${own.map((x) => { const f = fate(me, `insc ${x.id}`), i = ins.get(x.id)?.i; return PT.row({ key: x.id, title: x.t, thumb: x.map ? `map ${x.map}` : '', sub: f?.busy ? GOING : i ? e(no(i)) : '', side: `${i && !f?.busy ? `<button type="button" class="alt sm" data-send="${e(x.id)}">Send</button>` : ''}${PT.arrow(href(x.map ? `map/${x.map}` : `inscription/${x.id}`))}` }); }).join('')}</div>${RESCUE}`;
  wire(v, me);
  PT.thumbs(v, `ord ${c}`, thumbOf(me));
  const go = await PT.picks(v, a, s, (id) => {
    if (!id) return newName(a, s, me, d);
    const x = own.find((y) => y.id === id);
    if (!x || ins.has(id)) return one(a, s, me, d, id);
    a.innerHTML = `${PT.head(x.t)}<p>${xa(`inscription/${id}`, 'Look at it in the explorer')}</p><p class="muted small">It is not among the newest ${ins.size} inscriptions of this address, so it cannot be sent from here yet.</p>`;
    return true;
  });
  v.querySelectorAll('[data-send]').forEach((b) => { b.onclick = () => { go(b.dataset.send); at(a, '#dito')?.focus(); }; });
  return go;
}
function newName(a, s, me, data) {
  const d = PT.draft(s, 'new'), c = me.chain, btc = c === 'btctest', end = data.map_suffix || (btc ? '.bitmap' : '.litemap'), tld = btc ? '.sats' : '.ltc', map = d.kind === 'map';
  const full = (t) => (map ? `${t}${end}` : t.includes('.') ? t : `${t}${tld}`);
  if (map) d.block ??= String(data.tip || '');
  a.innerHTML = `${PT.head('New name or block')}${PT.chips([['', 'A name'], ['map', 'A block']], map ? 'map' : '')}<div class="nf"></div><div class="shot" data-still></div><p class="muted small cap"></p><div class="ft"></div>`;
  PT.onChip(a, (k) => { d.kind = k; newName(a, s, me, data); KIT.remember(a); const b = at(a, '[data-back]'); if (b) b.onclick = () => X.panel('M'); });
  let ft = null;
  const step = (n) => `<button type="button" class="alt sm" data-do="${n}" aria-label="${n === 'prev' ? 'The block before' : 'The next block'}">${n === 'prev' ? '‹' : '›'}</button>`;
  const nf = PT.field(at(a, '.nf'), { id: 'dnname', label: map ? 'Block' : 'Name', hint: map ? 'its height' : 'e.g. anna', d, f: map ? 'block' : 'name', lower: true, attrs: map ? 'inputmode="numeric" maxlength="10"' : 'maxlength="200"', unit: map ? `${step('prev')}${step('next')}` : `<span class="muted">${tld}</span>`,
    empty: map ? 'Which block?' : 'It needs a name.', changed: () => ft?.changed(), next: () => ft.go(), note: `${map ? 'Whoever inscribes a block first owns it.' : 'Whoever inscribes a name first owns it.'}`,
    check: async (t) => {
      if (map ? !/^(0|[1-9]\d{0,9})$/.test(t) : /\s/.test(t)) return map ? 'Its height, only digits.' : 'A name has no spaces.';
      if (map) picture(t);
      return (await ask('check', { chain: c, kind: map ? 'map' : 'name', key: map ? t : full(t) })).free ? { ok: `${full(t)} is free ✓` } : `${full(t)} is taken.`;
    } });
  PT.does(a, { prev: () => nf.set(String(Math.max(0, Number(nf.value() || data.tip) - 1))), next: () => nf.set(String(Math.min(data.tip, Number(nf.value() || 0) + 1))) });
  function picture(t) {
    const el = at(a, '.shot'), p = at(a, '.cap');
    blockMap(c, t).then(({ pic, n }) => { if (nf.value() !== t || !el.isConnected) return; const b = document.createElement('div'); b.className = 'dbig'; pic.className = 'dimg'; b.append(pic); el.replaceChildren(b); p.textContent = `${many(n, 'transaction')}, one square each (bigger = more paid out).`; }, () => { if (nf.value() === t) { el.replaceChildren(); p.textContent = ''; } });
  }
  ft = PT.foot(at(a, '.ft'), { id: 'dnngo', net: c, d, by: me.who, it: 'It is yours', button: () => (nf.value() ? `Get ${full(nf.value())}` : 'Get it'),
    make: async (still) => {
      const t = full(await nf.good(still));
      return { steps: [{ insc: { ctype: TEXT, data: enc(t) } }], what: `Get ${t}?`, ok: 'Get it', lines: [['It is', 'free right now. If someone else inscribes it in an earlier place, it is theirs']], log: { kind: 'name', text: `Get ${t}`, item: `oname ${t}`, fresh: t } };
    }, sent: () => { Object.assign(d, map ? { block: undefined, fee: '' } : { name: '', fee: '' }); F.redraw('names', 'insc'); } });
  return true;
}

// ------------------------------------------------------------------ Recover: was noch auf Taproot liegt (C15)
/** Coins on the background Taproot address belong on SegWit */
const hint = (d) => { const t = d.taproot; return t?.outputs ? `<div class="msg wait">${e(ST.coins(d.chain, t.total))} lie on your background Taproot address${t.carried ? ` (${many(t.carried, 'coin')} with inscriptions or runes)` : ''}. They belong on SegWit. <button type="button" class="link" data-do="key">Bring back to SegWit</button></div><div class="bk" data-keep="bk ${e(d.address)}"></div>` : ''; };
const RESCUE = '<div class="resc"><p class="muted small">Did something stop halfway? <button type="button" class="link" data-do="rec">Recover</button> finds coins and first parts that still lie on Taproot.</p><div class="found" data-keep="found"></div></div>';
const wire = (v, me) => PT.does(v, { rec: () => look(me, at(v, '.found')), key: () => bringBack(me, at(v, '.bk'), ['key']) });
/** Etwas in diesem Reiter tun: solange zeichnet ihn niemand neu, ein Fehler steht darunter */
const job = (el, f) => F.busy(async () => { try { return await f(); } catch (err) { X.msg(el, KIT.say(err.message)); return null; } });
const recovered = (o) => o.tx.outputs[0].value;
async function recover(s, { net, k, rate, after }) {
  if (after.length) return ALONE;
  const o = await ask('recover', { chain: net, address: k.addr, x: k.x, items: s.req.items, rate });
  return single(o, S.checkRecover(o, k), { value: recovered(o), carried: o.carried });
}
const bringBack = (me, el, items) => job(el, async () => {
  const r = await ST.run(me.chain, el, [{ do: 'recover', req: { items } }], { what: 'Bring it back to SegWit?', ok: 'Bring it back', by: me.who, fee: {}, log: { kind: 'self', text: 'Bring back to Native SegWit' },
    lines: (p) => [['Amount', coins(me, p.built[0].value)], ['Back to', me.addr], ...(p.built[0].carried ? [['Comes along', `${many(p.built[0].carried, 'coin')} with inscriptions or runes`]] : [])] });
  if (!r) return;
  el.innerHTML = '';
  X.toast('Sent. It is back on your address with the next block.');
  F.redraw(...SUBS.map((x) => x[0]));
});
function look(me, el) {
  return job(el, async () => {
    if (!await X.unlock(el)) return;
    X.msg(el, 'Looking …', 'wait');
    const k = ST.keysOf(me.chain, me.who), o = await ask('taproot', { chain: me.chain, address: me.addr, x: k.x }), rows = [], ready = [], u = (n) => e(coins(me, n));
    const row = (text, buttons = '') => rows.push(`<div class="dfound"><p>${text}</p>${buttons ? `<div class="row">${buttons}</div>` : ''}</div>`), back = (id) => `<button type="button" class="alt" data-back-to="${e(id)}">Bring back to SegWit</button>`;
    if (o.key.outputs) { ready.push('key'); row(`<b>Background Taproot address</b>: ${u(o.key.total)} in ${many(o.key.outputs, 'coin')}${o.key.carried ? ` (${o.key.carried} with inscriptions or runes, they come along)` : ''}.`, back('key')); }
    for (const c of o.commits) {
      const what = c.kind === 'etch' ? `The rune <b>${e(c.form?.rune || '?')}</b>` : c.kind === 'moonbrix' ? 'A MoonBrix command' : c.kind === 'pack' ? 'The payment for a card pack' : `An inscription: ${e(kindOf(c.content_type))}, ${e(PT.size(Number(c.size || 0)))}`, who = ownerOf(me, c);
      if (who !== me.who.n) { row(`${what}. ${elsewhere(who)}`, openIt(who)); continue; }
      if (c.kind === 'pack' && await P.busy(me.chain, c.id)) { row(`${what}. The pack goes out by itself.`); continue; }
      if (c.state !== 'ready') { row(`${what}: ${c.state === 'unseen' ? 'this arcade does not see its first part right now. It can still arrive.' : 'its first part waits for its block.'}`); continue; }
      ready.push(c.id);
      const wait = c.kind === 'etch' && !c.name_taken && c.blocks_left > 0;
      row(`${what}: ${u(c.value)} in its first part.${c.name_taken ? ' Someone else created it in the meantime.' : wait ? ` ${c.confirmations} of 6 blocks.` : ''}`,
        `${c.kind === 'etch' && !c.name_taken && !wait ? '<button type="button" data-runes>Finish it</button>' : c.kind === 'inscription' ? `<button type="button" data-ins="${e(c.id)}">Finish it (choose the file)</button>` : ''}${back(c.id)}`);
    }
    if (ready.length > 1) rows.push('<div class="row"><button type="button" class="alt" data-all>Bring all back to SegWit</button></div>');
    el.innerHTML = rows.length ? `${rows.join('')}<div class="res"></div>` : '<p class="msg ok">Nothing there: everything is on your SegWit address.</p>';
    const res = at(el, '.res');
    el.querySelectorAll('[data-back-to]').forEach((b) => { b.onclick = () => bringBack(me, res, [b.dataset.backTo]); });
    el.querySelectorAll('[data-runes]').forEach((b) => { b.onclick = () => F.go('runes'); });
    el.querySelectorAll('[data-ins]').forEach((b) => { b.onclick = () => finishInsc(me, res, o.commits.find((x) => x.id === b.dataset.ins)); });
    const all = at(el, '[data-all]');
    if (all) all.onclick = () => bringBack(me, res, ready);
    wireOpen(el);
  });
}
/** Der Commit ist da, der zweite Teil fehlt: mit derselben Datei findet die Box ihn wieder */
function finishInsc(me, el, c) {
  const f = document.createElement('input');
  f.type = 'file';
  f.onchange = () => job(el, async () => {
    const data = new Uint8Array(await f.files[0].arrayBuffer()), k = ST.keysOf(me.chain, me.who);
    if (T.hex(T.commitFor(k.tap.priv, c.content_type, data).scriptPubKey) !== c.script) throw new Error(`That file is not the one of this inscription (${c.content_type}, ${KIT.fmt(c.size)} bytes).`);
    const r = await ST.run(me.chain, el, [{ insc: { ctype: c.content_type, data } }], { what: 'Finish this inscription?', ok: 'Finish it', by: me.who, fee: {}, lines: [['What', `${kindOf(c.content_type)}, ${PT.size(data.length)}`]], log: { kind: 'insc', text: 'Finish an inscription', item: 'insc new', fresh: kindOf(c.content_type) } });
    if (r) { el.closest('.found').innerHTML = ''; X.toast('Sent. It is there with the next block.'); F.redraw('insc'); }
  });
  f.click();
}
