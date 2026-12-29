// MoonBrix im Wallet: der Rahmen der acht Unterreiter, dazu Namen, TLDs, Apps und Protokoll. Token, NFTs und die Boerse stehen in mbtoken.js,
// Dateien in mbfiles.js. Es gilt die Kette des Wallets: Kotia (Absender ist der Account) oder Litecoin und Bitcoin (Absender ist seine
// Native-SegWit-Adresse).
//
// Seit Paket 6 (Plan /state/log/website-plan-2026-12-26.md): in der Mitte steht, was man hat; rechts das Angeklickte mit seinen Knoepfen, alles
// schon ausgefuellt, oder "New …" (parts.js). Was zusammengehoert, bestaetigt man einmal (steps.js). Gesendet wird nur auf Klick.
//
// Accounts (Paket 4): Namen, TLDs, Dateien, Apps und neue Token gehoeren dem Wallet und liegen auf Account 1. Token und NFTs halten,
// verschicken und handeln kann jeder Account fuer sich.
import * as K from './mbtoken.js?v=8';
import * as MF from './mbfiles.js?v=3';
import * as U from './upload.js?v=25';
import * as KIT from './kit.js?v=6';
import * as MB from './moonbrix.js?v=10';
import * as ST from './steps.js?v=3';
import * as PT from './parts.js?v=3';

// Helfer aus app.js: {api, esc, pep, msg, toast, confirmCard, unlock, loadParams, chainParams, chain, acct, pot, mb, panel, setBusy, named, dustFor, checkDust, feeFields,
// readFees, priceLines, fate, flying, going, pay}
let X = null;
export function setup(x) { X = x; K.setup(x, H); MF.setup(x, H); }

const NETS = ['kot', 'ltctest', 'ltc', 'btctest', 'btc'];
/** Die Kette des Wallets, wenn MoonBrix dort laeuft, sonst Kotia */
const net = () => (NETS.includes(X.chain()) ? X.chain() : 'kot'), kot = () => net() === 'kot';
const cpOf = (n) => (X.chainParams()?.chains || []).find((c) => c.chain === n) || null;
const unit = () => ST.unitOf(net()), name = () => ST.nameOf(net());
const e = (s) => X.esc(s), at = (el, s) => el.querySelector(s);
const on = (n, m, p = []) => X.mb(m, p, n), mb = (m, p = []) => on(net(), m, p);
/** Die eigene Adresse auf der Kette (`by`: sonst Account 1): Kotia = der Account; sonst seine SegWit-Adresse; null, solange die Seite
 *  gesperrt ist oder die Kettenparameter fehlen */
function addrOn(n, by = X.acct()) { return !by || (n !== 'kot' && !cpOf(n)) ? null : ST.senderOn(n, by); }
const myAddr = () => addrOn(net()), openAddr = () => addrOn(net(), X.pot());
// Der MoonBrix-Explorer der Box (Nutzer 2026-12-25), immer in einem neuen Tab: das Wallet bleibt offen
const XPL = { kot: '', ltctest: '/tltc', ltc: '/ltc', btctest: '/tbtc', btc: '/btc' };
const href = (path) => `/moonbrix-explorer${XPL[net()]}/${path}`;
const xa = (path, html) => `<a href="${e(href(path))}" target="_blank" rel="noopener">${html}</a>`;
/** Dieselbe Box, der Index des Explorers: er kennt, was der Knoten nicht sortiert hat (Dateien einer Adresse, Namen der Token) */
const xapi = (path, n = net()) => X.api(`/moonbrix-explorer/api/${{ kot: 'kot', ltctest: 'tltc', ltc: 'ltc', btctest: 'tbtc', btc: 'btc' }[n]}/${path}`);

export const PUBLIC_TLD = 'lwq';   // Nutzer 2026-12-19: die oeffentliche TLD von LiteWorlds ist .lwq
const SUBS = [['names', 'Names'], ['tlds', 'TLDs'], ['tok', 'Tokens'], ['nft', 'NFTs'], ['dex', 'DEX'], ['files', 'Files'], ['apps', 'Apps'], ['proto', 'Protocol']];
const EACH = ['tok', 'nft', 'dex'];   // hier gilt der offene Account, sonst Account 1
const ipNum = (s) => s.split('.').reduce((a, x) => a * 256 + Number(x), 0);
const ipText = (n) => [24, 16, 8, 0].map((b) => Math.floor(n / 2 ** b) % 256).join('.');
const okName = (s) => /^[a-z0-9_-]{1,32}$/.test(s), NAME_RULE = '1–32 of a–z, 0–9, - and _';
const okTld = (s) => /^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$/.test(s);
const full = (x) => `${x.name || x.ip}.${x.tld}`, ipKey = (x) => `${x.tld} ${x.ip}`;
const times = (n, one, more = `${one}s`) => `${KIT.fmt(n)} ${n === 1 ? one : more}`;

const paneKey = (s) => `${net()} ${EACH.includes(s) ? openAddr() : myAddr()} ${s}`;
const spot = (s) => PT.spot(`mb ${paneKey(s)}`);
const nOf = (s) => (EACH.includes(s) ? X.pot().n : 0);
const F = PT.frame({ id: 'mbsub', subs: SUBS, key: paneKey, spot, who: () => `${net()} ${X.pot()?.n || 0}`, stand: () => mb('mb_status').then((s) => s?.height),
  ready: () => { if (kot()) return true; X.loadParams().catch(() => {}); return !!myAddr(); }, fn: () => ({ names, tlds, tok: K.tokens, nft: K.nfts, dex: K.dex, files: MF.files, apps, proto }),
  // ein anderer Account ist offen: was hier steht, gehoert dem Wallet
  note: (s) => (!EACH.includes(s) && X.pot().n ? '<p class="muted small">Names, TLDs, files and apps belong to the whole wallet. They live on Account 1, and it pays for them.</p>' : '') });
const { go, count, redraw } = F;
/** Was die anderen Dateien dieses Reiters von hier brauchen */
const H = {
  net, kot, unit, name, on, mb, xa, href, xapi, spot, go, count, redraw, again: F.again, full, ipKey, times, addrOn, me: openAddr, main: myAddr, busy: F.busy,
  /** Was mit einem Ding des Unterreiters `s` gerade geschieht (activity.js) */
  fate: (s, item, spanAt = null) => { const f = X.fate(net(), item, { n: nOf(s), at: spanAt }); return f?.busy && f.fresh && s !== 'names' ? { ...f, busy: false } : f; },   // die Kette fuehrt es schon: dann ist es auch da
  flying: (s, item) => X.flying(net(), item, nOf(s)),
  /** Neues, das noch auf seinen Block wartet; es entsteht immer auf Account 1 */
  coming: (prefix) => X.going(net(), prefix, 0),
  /** Eigene Angebote des offenen Accounts, die noch auf ihren Block warten */
  selling: () => X.going(net(), '', nOf('dex'), 'sale').filter((w) => !w.item.startsWith('omni ')),
};

// ------------------------------------------------------------------ Einen Namen holen: freie IP und Name in einem Vorhaben
/** Die naechste freie IP ab 1.0.0.1 in dieser TLD (mb_tld liefert alle ihre IPs) */
function freeIp(t) {
  const taken = new Set((t.ips || []).map((x) => ipNum(x.ip)));
  for (let n = ipNum('1.0.0.1'); n < ipNum('255.255.255.255'); n++) if (!taken.has(n)) return ipText(n);
  throw new Error(`.${t.tld} is full.`);
}
// Ein Claim, der auf seinen Block wartet (Nutzer 2026-12-24: IP + Name in einem Rutsch): {net, addr, tld, name, ip, at, refused}. Solange er laeuft,
// zeigen erste Schritte, Namen-Kasten und Reiter das an; mit dem Block zeichnet X.named() alles neu
let wait = null, waitTimer = null;
const CLAIM_EVERY = 10e3, CLAIM_MOST = 3600e3;
/** Der wartende Claim dieses Wallets auf `n` (sonst null) */
export function claiming(n = net()) { return wait && wait.net === n && wait.addr === addrOn(n) ? wait : null; }
export const claimText = (w) => `${full(w)} is on its way – yours with the next block.`;
function watchClaim(w) {
  clearTimeout(waitTimer);
  wait = w;
  waitTimer = setTimeout(() => claimTick(w).catch(() => {}).then(() => { if (wait === w) watchClaim(w); }), CLAIM_EVERY);
}
function claimEnd(text = '') { clearTimeout(waitTimer); wait = null; if (text) X.toast(text); if (X.acct()) X.named(); }
async function claimTick(w) {
  if (wait !== w) return;
  if (!X.acct() || Date.now() - w.at > CLAIM_MOST) return claimEnd();
  if (await w.refused()) return claimEnd();   // den Grund nennt die Meldung (activity.js)
  const v = await on(w.net, 'mb_ip', [w.tld, w.ip]);
  if (wait !== w || !v) return;
  if (v.owner === w.addr && (v.name || '') === w.name) claimEnd(`${full(w)} is yours.`);
}
/** Ein Claim ist draussen: ab jetzt auf seinen Block achten */
function claimed(n, x, txid) { watchClaim({ net: n, addr: addrOn(n), ...x, at: Date.now(), refused: ST.refusal(n, txid) }); X.named(); }
const claimSteps = ({ tld, ip, name: nm }, have = false) => [...(have ? [] : [{ id: 'ip', cmd: { cmd: 'ipClaim', tld, ip } }]), ...(nm ? [{ cmd: { cmd: 'ipName', tld, ip, name: nm } }] : [])];
const nameLog = (text, x) => ({ kind: 'name', text, item: `ip ${ipKey(x)}` });

/** Der erste Name, aus den ersten Schritten (Kotia, .lwq). `box` bekommt Karte und Meldungen. `coins` {amount, get()} holt vorher die Coins vom
 *  Faucet: alles in einem Block und mit einer Bestaetigung; `parent`: die eigene Zahlung, die noch auf ihren Block wartet und schon bezahlen soll.
 *  Solange das laeuft, kann niemand das Wallet wechseln */
export async function claimName(box, raw, opts = {}) {
  return F.busy(async () => { X.setBusy(true); try { return await firstName(box, raw, opts); } finally { X.setBusy(false); } });
}
async function firstName(box, raw, { coins = null, parent = '' }) {
  const n = 'kot', nm = String(raw || '').trim().toLowerCase(), tld = PUBLIC_TLD, now = claiming(n), me = addrOn(n);
  if (!okName(nm)) throw new Error(`A name has ${NAME_RULE}.`);
  if (now) return X.msg(box, claimText(now), 'wait');
  const [t, taken, mine] = await Promise.all([on(n, 'mb_tld', [tld]), on(n, 'mb_ip', [tld, nm]), on(n, 'mb_owner', [me])]);
  if (!t) throw new Error(`.${tld} does not exist yet.`);
  if (taken) throw new Error(`${nm}.${tld} is taken.`);
  const have = (mine?.ips || []).find((x) => x.tld === tld), x = { tld, ip: have?.ip || freeIp(t), name: nm }, steps = claimSteps(x, !!have);
  const o = { what: have?.name ? `Rename ${full(have)} to ${full(x)}?` : `Get ${full(x)}?`, lines: [['Your name', full(x)], ['IP', x.ip]], ok: 'Get it', fee: {}, log: nameLog(`Get ${full(x)}`, x) };
  const r = coins && !have ? await withCoins(box, x, steps, o, coins) : await ST.run(n, box, steps, { ...o, parent });
  if (r) claimed(n, x, r.ids?.ip || r.id);
  return null;
}
/** Coins vom Faucet holen und mit ihnen gleich den Namen: das Wechselgeld des einen Schritts bezahlt den naechsten */
async function withCoins(box, x, steps, o, coins) {
  const n = 'kot', size = steps.reduce((a, s) => a + 210 + MB.encode(s.cmd).length, 0), u = (v) => ST.coins(n, v);   // je Transaktion ein Eingang
  await KIT.feeFor(n, o.fee);
  for (let ok = 'again'; ok === 'again';) {
    const cost = Math.ceil(size * o.fee.rate);
    if (cost + 1e6 > coins.amount) throw new Error('The network fee is too high for the free coins.');
    ok = await KIT.askFee(o.fee, (f) => X.confirmCard(box, `Get ${full(x)} for free?`, [['You get', `${u(coins.amount)} from the faucet`], ['Your name', full(x)],
      ['Fee', `about ${u(cost)} for two transactions, paid from these coins`], ['Left for you', `about ${u(coins.amount - cost)}`]], 'Get it free', { fee: f, details: [['IP', x.ip]] }));   // ohne die rote Echtgeld-Warnung: bezahlt wird nur aus dem Geschenk
    if (!ok) { X.msg(box, 'Cancelled.', 'muted'); return null; }
  }
  X.msg(box, 'Getting your free coins …', 'wait');
  const got = await coins.get();
  X.msg(box, 'Your coins are on their way. Requesting your name …', 'wait');
  for (let i = 1; ; i++) {
    try { return await ST.run(n, box, steps, { ...o, parent: got.txid, ask: false }); } catch (err) {
      if (i < 4 && /not in the mempool/.test(err.message)) { await ST.sleep(1.5); continue; }   // der Knoten hat die Zahlung noch nicht einsortiert
      throw err.finish ? err : new Error(`Your ${u(coins.amount)} are on their way, but the name could not be requested yet (${err.message}). Enter it again after the next block.`);
    }
  }
}

// ------------------------------------------------------------------ Was app.js braucht (der Rahmen selbst: parts.js frame)
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { F.forget(); listed.clear(); renewed.clear(); clearTimeout(waitTimer); wait = null; K.forget(); MF.forget(); }
/** Den offenen Reiter "Names" auffrischen (ein Claim ist unterwegs oder fertig) */
export const namesRefresh = () => redraw('names');
/** Ein Kauf oder Verkauf hat etwas geaendert (buy.js) */
export const bought = () => redraw('dex', 'nft', 'tok');
export const { tick, news, choose, draw } = F;

// ------------------------------------------------------------------ Names
const listed = new Map();   // "Kette TLD Adresse" -> {at, ok}: laesst eine TLD mit Liste diese Adresse ein?
/** Die TLDs, in denen dieses Wallet noch einen Namen bekommt: .lwq zuerst, dann die eigenen. Wer irgendwo ausgeschlossen ist, erfaehrt es beim Tippen */
async function endings(all, ips) {
  const n = net(), me = myAddr(), had = (t) => ips.filter((x) => x.tld === t).length;
  let asks = 0;
  const may = async (t) => {
    if (t.owner === me) return true;
    if (!(t.limit > had(t.tld))) return false;
    if (t.mode === 1) return true;
    const k = `${n} ${t.tld} ${me}`, c = listed.get(k);
    if (c && Date.now() - c.at < 600e3) return c.ok;
    if (++asks > 20) return false;
    const x = await mb('mb_tld', [t.tld]), ok = !!x?.list?.includes(me);
    listed.set(k, { at: Date.now(), ok });
    return ok;
  };
  const ok = await Promise.all(all.map(may)), rank = (t) => (t.tld === PUBLIC_TLD ? 0 : t.owner === me ? 1 : 2);
  return all.filter((_, i) => ok[i]).sort((x, y) => rank(x) - rank(y) || x.tld.localeCompare(y.tld)).map((t) => t.tld);
}

async function names(v, a) {
  const s = spot('names'), [m, all] = await Promise.all([mb('mb_owner', [myAddr()]), mb('mb_tlds')]), ips = m?.ips || [], now = claiming();
  const ends = await endings(all, now ? [...ips, now] : ips), fate = (x) => H.fate('names', `ip ${ipKey(x)}`);
  count({ names: ips.length, tlds: (m?.tlds || []).length });
  v.innerHTML = `<h2>Your names <span class="hx">${e(name())}</span></h2><div class="plist">${PT.plus(ips.length ? 'New name' : 'Get a name', ips.length ? '' : 'Others can pay you and write to you by it')}
    ${now && !ips.some((x) => ipKey(x) === ipKey(now)) ? `<div class="pick going"><span class="pw"><b>${e(full(now))}</b><small>on its way, yours with the next block</small></span></div>` : ''}
    ${ips.map((x, i) => PT.row({ key: ipKey(x), title: full(x), sub: fate(x)?.busy ? '<span class="going">sending …</span>' : `${x.name ? e(x.ip) : 'no name yet'}${!i && ips.length > 1 ? (x.name ? ' · the name others see' : ' · others see this number') : ''}`, side: PT.arrow(href(`ip/${x.ip}.${x.tld}`)) })).join('')}</div>`;
  return PT.picks(v, a, s, (k, other) => {
    if (!k) return newName(a, s, ips, ends);
    const x = ips.find((y) => ipKey(y) === k), f = H.fate('names', `ip ${k}`), [tld, ip] = k.split(' ');
    if (!x) return PT.gone(a, net(), f, `${ip}.${tld}`) || foreign(a, s, k, other);
    const t = all.find((y) => y.tld === tld);
    a.innerHTML = `${PT.head(full(x))}<div class="kv"><b>IP</b><span>${xa(`ip/${x.ip}.${x.tld}`, e(`${x.ip}.${x.tld}`))}</span>${x.since ? `<b>Yours since</b><span>block ${e(KIT.fmt(x.since[0]))}</span>` : ''}</div>${f?.busy ? PT.fateLine(net(), f) : ''}<div class="dd"></div>`;
    if (!(f?.busy && f.goes)) PT.deeds(at(a, '.dd'), s, [{ k: 'name', t: x.name ? 'Rename' : 'Give it a name', draw: (el) => rename(el, s, x) }, { k: 'give', t: 'Give', draw: (el) => give(el, s, x, t, ips) },
      { k: 'files', t: 'Files', run: () => go('files', '', (y) => { y.tab = k; y.dir = ''; }) }, { k: 'apps', t: 'Apps', run: () => go('apps') }]);
    return true;
  }, (k) => (s.asked === k && !ips.some((y) => ipKey(y) === k) ? mb('mb_ip', k.split(' ')) : null));
}
/** Aus dem Explorer (LW6): der Name gehoert jemand anderem. Wem, und was trotzdem geht */
function foreign(a, s, k, x) {
  const [tld, ip] = k.split(' ');
  if (s.asked !== k || !x) return PT.lost(a, s, k, `${ip}.${tld}`, `Nobody has ${ip}.${tld} on ${name()} right now.`);
  a.innerHTML = `${PT.head(full(x))}<div class="kv"><b>IP</b><span>${xa(`ip/${x.ip}.${x.tld}`, e(`${x.ip}.${x.tld}`))}</span><b>Belongs to</b><span class="brk">${xa(`address/${x.owner}`, e(X.nameOf(x.owner) || PT.short(x.owner)))}</span></div>
    <p class="muted small">This name on ${e(name())} belongs to someone else.</p><div class="row"><button type="button" data-do="pay">Send ${e(unit())} to its owner</button></div>`;
  PT.does(a, { pay: () => X.pay({ chain: net(), to: x.owner }) });
  return true;
}
function newName(a, s, ips, ends) {
  const d = PT.draft(s, 'new'), had = ips.find((x) => x.tld === PUBLIC_TLD), n = net();
  if (!ends.includes(d.tld)) d.tld = ends[0] || '';
  a.innerHTML = `${PT.head(ips.length ? 'New name' : 'Get a name')}${had && !ends.includes(PUBLIC_TLD) ? `<p class="small">You have <b>${e(full(had))}</b>: .${PUBLIC_TLD} gives one name per address. <button type="button" class="link" data-do="old">${had.name ? 'Rename it' : 'Give it a name'}</button></p>` : ''}
    ${ends.length ? '<div class="nf"></div><div class="mo"></div><div class="ft"></div>' : `<p class="muted">No other ending lets you in right now. With your own TLD you make as many names as you like.</p><div class="row"><button type="button" class="alt" data-do="tld">Look at the TLDs</button></div>`}`;
  PT.does(a, { old: () => go('names', ipKey(had)), tld: () => go('tlds') });
  if (!ends.length) return true;
  const known = new Map();   // TLD -> {at, t}: beim Tippen reicht ihr Stand von eben
  const tldOf = async (fresh) => { const k = d.tld, c = known.get(k); if (!fresh && c && Date.now() - c.at < 60e3) return c.t; const t = await mb('mb_tld', [k]); known.set(k, { at: Date.now(), t }); return t; };
  let ft = null, ipf = null;
  const changed = () => ft?.changed();
  const f = PT.field(at(a, '.nf'), { id: 'nn', label: 'Your name', d, f: 'name', hint: 'your name', lower: true, attrs: 'maxlength="32"', changed, next: () => ft.go(),
    unit: ends.length > 1 ? `<select id="nntld" aria-label="Ending">${ends.map((t) => `<option value="${e(t)}"${t === d.tld ? ' selected' : ''}>.${e(t)}</option>`).join('')}</select>` : `<span class="muted">.${e(d.tld)}</span>`,
    check: async (x) => {
      if (!okName(x)) return NAME_RULE;
      const [t, ip] = await Promise.all([tldOf(), mb('mb_ip', [d.tld, x])]), me = myAddr();
      if (!t) return `.${d.tld} does not exist.`;
      if (ip) return `${x}.${d.tld} is taken`;
      if (t.owner !== me && (t.mode === 0) !== !!t.list?.includes(me)) return `.${d.tld} does not let your address in.`;
      return { ok: `${x}.${d.tld} is free ✓` };
    } });
  const pick = at(a, '#nntld');
  if (pick) pick.onchange = () => { d.tld = pick.value; f.look(0); ipf.look(0); changed(); };
  at(a, '.mo').innerHTML = PT.extra('<div class="ip"></div>', !!d.ip);
  ipf = PT.field(at(a, '.ip'), { id: 'nnip', label: 'A certain IP', d, f: 'ip', hint: 'empty: the next free one', changed, check: async (x) => {
    if (!/^\d{1,3}(\.\d{1,3}){3}$/.test(x) || x.split('.').some((b) => Number(b) > 255 || String(Number(b)) !== b) || x === '0.0.0.0' || x === '255.255.255.255') return 'An IP looks like 10.0.0.1';
    return await mb('mb_ip', [d.tld, x]) ? `${x}.${d.tld} is taken` : { ok: `${x}.${d.tld} is free ✓` };
  } });
  ft = PT.foot(at(a, '.ft'), { id: 'nngo', net: n, d, by: X.acct(), button: () => { const x = f.value(); return x ? `Get ${x}.${d.tld}` : ipf?.value() ? `Get ${ipf.value()}.${d.tld}` : 'Get this name'; },
    make: async (still) => {
      const ip = await ipf.good(still), nm = await f.good(still);
      if (!nm && !ip) { if (still) return null; f.input.focus(); throw new Error('Which name? Write it into the field above.'); }
      const t = await tldOf(!still);
      if (!t) throw new Error(`.${d.tld} does not exist.`);
      const x = { tld: d.tld, ip: ip || freeIp(t), name: nm };
      return { steps: claimSteps(x), what: `Get ${full(x)}?`, lines: [['Your name', nm ? full(x) : 'none yet, only the IP'], ['IP', x.ip]], ok: 'Get it', log: nameLog(`Get ${full(x)}`, x), it: 'It is yours', x };
    }, sent: (r, w) => { delete s.d.new; claimed(n, w.x, r.ids?.ip || r.id); redraw('names'); } });
  return true;
}
function rename(el, s, x) {
  const d = PT.draft(s, 'name', ipKey(x)), first = d.name === undefined;
  if (first) d.name = x.name || '';
  el.innerHTML = '<div class="nf"></div><div class="ft"></div>';
  let ft = null;
  const f = PT.field(at(el, '.nf'), { id: 'nr', label: 'New name', d, f: 'name', lower: true, attrs: 'maxlength="32"', unit: `<span class="muted">.${e(x.tld)}</span>`, note: x.name ? 'Empty takes the name off the IP.' : '', changed: () => ft?.changed(), next: () => ft.go(),
    check: async (n) => (n === x.name ? '' : !okName(n) ? NAME_RULE : await mb('mb_ip', [x.tld, n]) ? `${n}.${x.tld} is taken` : { ok: `${n}.${x.tld} is free ✓` }) });
  ft = PT.foot(at(el, '.ft'), { id: 'nrgo', net: net(), d, by: X.acct(), button: () => (f.value() || !x.name ? `Name it ${f.value() ? `${f.value()}.${x.tld}` : '…'}` : 'Take the name off'),
    make: async (still) => {
      const n = await f.good(still);
      if (n === (x.name || '')) { if (still) return null; throw new Error(n ? `Its name is ${n}.${x.tld} already.` : 'Write the name into the field above.'); }
      return { steps: [{ cmd: { cmd: 'ipName', tld: x.tld, ip: x.ip, name: n } }], what: n ? `Name ${x.ip}.${x.tld} “${n}.${x.tld}”?` : `Take the name off ${x.ip}.${x.tld}?`, lines: x.name ? [['Until now', full(x)]] : [], log: nameLog(n ? `Rename ${full(x)} to ${n}.${x.tld}` : `Take the name off ${full(x)}`, x) };
    }, sent: () => { delete s.d.name; redraw('names'); } });
}
function give(el, s, x, t, ips) {
  const d = PT.draft(s, 'give', ipKey(x)), me = myAddr();
  el.innerHTML = '<div class="tf"></div><div class="ft"></div>';
  let ft = null;
  const to = PT.to(at(el, '.tf'), { id: 'ng', net: net(), mode: 'mb', self: me, d, changed: () => ft?.changed(), next: () => ft.go() });
  const last = t && t.owner !== me && t.limit <= ips.filter((y) => y.tld === x.tld).length;
  ft = PT.foot(at(el, '.ft'), { id: 'nggo', net: net(), d, by: X.acct(), button: () => { const r = to.target(); return `Give ${full(x)}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async (still) => {
      const r = await to.need(still);
      return { steps: [{ cmd: { cmd: 'ipGive', tld: x.tld, ip: x.ip, to: await PT.scriptOf(net(), r.address) } }], what: `Give ${full(x)} away?`, lines: [PT.toLine(r), ['Goes along', 'its folders, files, apps, tokens and collections']], ok: 'Give it away',
        warn: [...PT.toWarn(r), last ? `You cannot get another .${x.tld} name with this address afterwards.` : ''], log: { ...nameLog(`Give ${full(x)}`, x), ...PT.toLog(r), goes: true } };
    }, sent: () => { delete s.d.give; redraw('names'); } });
}

// ------------------------------------------------------------------ TLDs
/** Wer in einer TLD einen Namen bekommt, in Worten (rules.rs ip_claim: Liste, Art der Liste, Grenze je Adresse) */
const whoIn = (t) => (t.limit === 0 ? 'me' : t.mode === 0 ? 'only' : t.list?.length ? 'but' : 'all');
const WHO = { all: 'Everyone', but: 'Everyone except …', only: 'Only these people', me: 'Only me' };
/** Was eine TLD kostet: nach ihrer Laenge, nach dem Ablauf der Preise nichts. null: es gibt keinen Preis */
function priceOf(st, t) {
  const a = st?.activation;
  if (!a) return null;
  if (term(st)?.over) return 0;
  const p = (a.prices || []).filter((x) => Number(x[0]) <= t.length).sort((x, y) => Number(y[0]) - Number(x[0]))[0];
  return p ? Number(p[1]) : null;
}
const names24 = 24;
async function tlds(v, a) {
  const me = myAddr(), s = spot('tlds'), [all, st, m] = await Promise.all([mb('mb_tlds'), mb('mb_status'), mb('mb_owner', [me])]), ips = m?.ips || [];
  const mine = all.filter((t) => t.owner === me), rest = all.filter((t) => t.owner !== me), most = names24 + s.more;
  count({ tlds: mine.length, names: ips.length });
  const say = (t) => (t.limit === 0 ? 'names only for its owner' : `${t.mode === 0 ? 'names for chosen people' : 'open to others'} · ${times(t.limit, 'name')} each`);
  const line = (t) => PT.row({ key: t.tld, title: `.${t.tld}`, sub: H.fate('tlds', `tld ${t.tld}`)?.busy ? '<span class="going">sending …</span>' : `${t.owner === me ? 'yours · ' : ''}${e(say(t))}`, side: PT.arrow(href(`tld/${t.tld}`)) });
  v.innerHTML = `<h2>TLDs <span class="hx">${e(name())}</span></h2><div class="plist">${PT.plus('New TLD', 'Your own ending, like .lwq')}${H.coming('tld ').filter((w) => !all.some((t) => w.item === `tld ${t.tld}`)).map((w) => PT.coming(w.title)).join('')}${mine.map(line).join('')}${rest.slice(0, most).map(line).join('')}</div>${rest.length > most ? PT.MORE : ''}`;
  PT.more(v, s, 50, () => redraw('tlds'));
  return PT.picks(v, a, s, (k, t) => {
    if (!k) return newTld(a, s, st);
    const f = H.fate('tlds', `tld ${k}`);
    if (!t) return false;
    const yours = t.owner === me, l = t.ips || [], shown = l.slice(0, names24 + (s.ips || 0));
    a.innerHTML = `${PT.head(`.${k}`, yours ? 'yours' : '')}<div class="kv"><b>Names for</b><span>${e({ all: 'everyone', but: `everyone except ${times(t.list?.length || 0, 'person', 'people')}`, only: `${times(t.list?.length || 0, 'chosen person', 'chosen people')}`, me: yours ? 'only you' : 'only its owner' }[whoIn(t)])}</span>
      ${t.limit ? `<b>Each gets</b><span>${e(times(t.limit, 'name'))}</span>` : ''}${yours ? '' : `<b>Owner</b><span class="brk">${xa(`address/${t.owner}`, e(PT.short(t.owner)))}</span>`}${t.message ? `<b>Message</b><span class="brk">${e(t.message)}</span>` : ''}</div>${f?.busy ? PT.fateLine(net(), f) : ''}<div class="dd"></div>
      <h3>Names <span class="hx">${e(KIT.fmt(l.length))}</span></h3>${l.length ? `<div class="slist">${shown.map((x) => `<div>${xa(`ip/${x.ip}.${k}`, e(full({ ...x, tld: k })))}<span class="muted small">${x.owner === me ? 'yours' : e(PT.short(x.owner))}</span></div>`).join('')}</div>${l.length > shown.length ? '<p><button type="button" class="link" data-do="ips">Show more</button></p>' : ''}` : '<p class="muted small">None yet.</p>'}`;
    PT.does(a, { ips: () => { s.ips = (s.ips || 0) + 100; redraw('tlds'); } });
    const had = ips.filter((x) => x.tld === k).length, may = yours || (t.limit > had && (t.mode === 0) === !!t.list?.includes(me));
    if (!(f?.busy && f.goes)) PT.deeds(at(a, '.dd'), s, [yours && { k: 'set', t: 'Settings', draw: (el) => settings(el, s, t) }, yours && { k: 'give', t: 'Give', draw: (el) => giveTld(el, s, t) },
      may && { k: 'name', t: `Get a name on .${k}`, run: () => go('names', '', (y) => { PT.draft(y, 'new').tld = k; }) }]);
    return true;
  }, (k) => mb('mb_tld', [k]));
}
function newTld(a, s, st) {
  const d = PT.draft(s, 'new'), n = net(), fa = st?.activation?.fee;
  a.innerHTML = `${PT.head('New TLD')}<div class="nf"></div><div class="mo"></div><div class="ft"></div><p class="muted small">You yourself can make any number of names in it. Everyone else gets one; both can be changed later.</p>`;
  let ft = null;
  const changed = () => ft?.changed();
  const f = PT.field(at(a, '.nf'), { id: 'tn', label: 'Your ending', d, f: 'tld', lower: true, hint: 'e.g. moon', attrs: 'maxlength="32"', empty: 'Which ending? Write it into the field.', changed, next: () => ft.go(),
    check: async (raw) => {
      const t = raw.replace(/^\./, ''), p = priceOf(st, t);
      if (!okTld(t)) return '1–32 of a–z, 0–9 and - (not at the start or end)';
      if (p === null) return 'MoonBrix has no price for this length.';
      if (await mb('mb_tld', [t])) return `.${t} is taken`;   // frisch: der Preis ist auch weg, wenn die Kette den Claim ablehnt (D2)
      return { ok: `.${t} is free ✓ · ${p > 0 ? ST.coins(n, p) : 'costs only the network fee'}` };
    } });
  at(a, '.mo').innerHTML = PT.extra(`<label for="tw">Who gets a name in it</label><select id="tw"><option value="1">Everyone</option><option value="0"${d.mode === '0' ? ' selected' : ''}>Only the people I choose</option></select>
    <label for="tmsg">Message (stays for ever)</label><textarea id="tmsg" rows="2">${e(d.message || '')}</textarea>`, !!(d.message || d.mode === '0'));
  at(a, '#tw').onchange = (ev) => { d.mode = ev.target.value; changed(); };
  at(a, '#tmsg').oninput = (ev) => { d.message = ev.target.value; changed(); };
  ft = PT.foot(at(a, '.ft'), { id: 'tngo', net: n, d, by: X.acct(), it: 'It is yours', button: () => { const t = f.value().replace(/^\./, ''); return t ? `Get .${t}` : 'Get this TLD'; },
    make: async (still) => {
      const tld = (await f.good(still)).replace(/^\./, ''), p = priceOf(st, tld), message = (d.message || '').trim(), over = new TextEncoder().encode(message).length - 1000;
      if (over > 0) throw new Error(`The message is too long by ${over} (letters like ä count twice).`);
      // Preis 0: keine Zahlung (ein Ausgang mit 0 Coins waere Staub); zwischen 0 und der Staubgrenze der Gebuehren-Adresse: auf die Grenze
      // anheben, die Regel verlangt nur "mindestens der Preis" (Nutzer 2026-12-20)
      const value = p > 0 ? Math.max(p, await X.dustFor(n, fa)) : 0;
      return { steps: [{ cmd: { cmd: 'tldClaim', tld, mode: Number(d.mode ?? 1), message }, pay: value ? [{ to: fa, value }] : [] }], what: `Get .${tld}?`, ok: 'Get it',
        lines: [['Price', !p ? 'free' : `${ST.coins(n, value)}${value > p ? ' (the smallest payment the chain carries)' : ''}`]], details: value ? [['Paid to', fa]] : [],
        warn: value ? `If someone else gets .${tld} in the same block before you, the price is lost.` : '', log: { kind: 'name', text: `Get .${tld}`, item: `tld ${tld}`, fresh: `.${tld}` } };
    }, sent: () => { delete s.d.new; redraw('tlds'); } });
  return true;
}
const seen = new Map();   // Adresse -> ihr Name auf dieser Kette, '' = keiner
/** Adressen einer Liste mit ihren Namen zeigen, sobald sie bekannt sind */
function nameThem(el) {
  const n = net();
  [...el.querySelectorAll('[data-who]')].slice(0, 40).forEach(async (x) => {
    const w = x.dataset.who, k = `${n} ${w}`;
    try { if (!seen.has(k)) seen.set(k, (await mb('mb_owner', [w]))?.shown || ''); } catch { return; }
    if (seen.get(k)) { x.textContent = seen.get(k); x.title = w; }
  });
}
/** Die Schritte von einem Stand zum anderen */
function changes(t, { who, list, limit }) {
  const mode = who === 'me' ? t.mode : who === 'only' ? 0 : 1, want = who === 'me' ? t.list : who === 'all' ? [] : list, most = who === 'me' ? 0 : limit, old = t.list || [], out = [], cmd = (c) => out.push({ cmd: { tld: t.tld, ...c } });
  if (t.mode !== mode) cmd({ cmd: 'listMode', mode });
  if (t.limit !== most) cmd({ cmd: 'ipLimit', limit: most });
  const off = old.filter((x) => !want.includes(x));
  if (off.length > 1 && off.length === old.length) cmd({ cmd: 'listClear' }); else off.forEach((x) => cmd({ cmd: 'listRemove', to: x }));
  want.filter((x) => !old.includes(x)).forEach((x) => cmd({ cmd: 'listAdd', to: x }));
  return out;
}
function settings(el, s, t) {
  const d = PT.draft(s, 'set', t.tld), n = net();
  if (!d.who) Object.assign(d, { who: whoIn(t), list: [...(t.list || [])], limit: String(t.limit || 1), to: '' });
  el.innerHTML = `<label for="ts">Who gets a name on .${e(t.tld)}</label><select id="ts">${Object.entries(WHO).map(([k, x]) => `<option value="${k}"${k === d.who ? ' selected' : ''}>${x}</option>`).join('')}</select>
    <div class="whof"><div class="people chips" data-still></div><div class="tf"></div><div class="row"><button type="button" class="alt sm" data-do="add">Add</button></div></div>
    <div class="lim"><label for="tl">Names each</label><input id="tl" type="number" min="1" max="1000000" value="${e(d.limit)}"></div><div class="ft"></div>`;
  let ft = null, to = null;
  const changed = () => ft?.changed(), people = () => {
    const p = at(el, '.people');
    p.innerHTML = d.list.map((x, i) => `<span class="person"><span data-who="${e(x)}">${e(PT.short(x))}</span><button type="button" class="link" data-off="${i}" aria-label="Take off">×</button></span>`).join('');
    p.querySelectorAll('[data-off]').forEach((b) => { b.onclick = () => { d.list.splice(Number(b.dataset.off), 1); people(); changed(); }; });
    nameThem(p);
  };
  const show = () => { at(el, '.whof').classList.toggle('hidden', !['but', 'only'].includes(d.who)); at(el, '.lim').classList.toggle('hidden', d.who === 'me'); };
  const typed = () => ['but', 'only'].includes(d.who) && !!to.typed();
  /** Wer im Feld steht, kommt auf die Liste */
  const add = async (still) => { const x = await to.need(still); if (!d.list.includes(x.address)) d.list.push(x.address); d.to = ''; KIT.put(to.input, ''); people(); };
  at(el, '#ts').onchange = (ev) => { d.who = ev.target.value; show(); changed(); };
  at(el, '#tl').oninput = (ev) => { d.limit = ev.target.value; changed(); };
  to = PT.to(at(el, '.tf'), { id: 'tp', net: n, mode: 'mb', label: 'Add a person', self: myAddr(), d, changed, next: () => add().then(changed, () => {}) });
  PT.does(el, { add: () => add().then(changed, () => {}) });
  people(); show();
  ft = PT.foot(at(el, '.ft'), { id: 'tsgo', net: n, d, by: X.acct(), button: () => 'Save',
    make: async (still) => {
      if (typed()) { if (still) return null; await add(); }
      const limit = Number(d.limit);
      if (d.who !== 'me' && (!Number.isInteger(limit) || limit < 1)) throw new Error('Names each: a whole number from 1.');
      if (d.who === 'only' && !d.list.length) throw new Error('Add at least one person, or choose “Only me”.');
      const steps = changes(t, { who: d.who === 'but' && !d.list.length ? 'all' : d.who, list: d.list, limit });
      if (!steps.length) { if (still) return null; throw new Error('Nothing is different from before.'); }
      for (const x of steps) if (x.cmd.to) x.cmd.to = await PT.scriptOf(n, x.cmd.to);
      return { steps, what: `Save the settings of .${t.tld}?`, lines: [['Names for', d.who === 'me' ? 'only you' : d.who === 'only' ? times(d.list.length, 'chosen person', 'chosen people') : d.who === 'but' && d.list.length ? `everyone except ${times(d.list.length, 'person', 'people')}` : 'everyone'], ...(d.who === 'me' ? [] : [['Each gets', times(limit, 'name')]])],
        log: { kind: 'name', text: `Settings of .${t.tld}`, item: `tld ${t.tld}` } };
    }, sent: () => { delete s.d.set; redraw('tlds'); } });
}
function giveTld(el, s, t) {
  const d = PT.draft(s, 'give', t.tld);
  el.innerHTML = '<div class="tf"></div><div class="ft"></div>';
  let ft = null;
  const to = PT.to(at(el, '.tf'), { id: 'tg', net: net(), mode: 'mb', self: myAddr(), d, changed: () => ft?.changed(), next: () => ft.go() });
  ft = PT.foot(at(el, '.ft'), { id: 'tggo', net: net(), d, by: X.acct(), button: () => { const r = to.target(); return `Give .${t.tld}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async (still) => {
      const r = await to.need(still);
      return { steps: [{ cmd: { cmd: 'tldGive', tld: t.tld, to: await PT.scriptOf(net(), r.address) } }], what: `Give .${t.tld} away?`, ok: 'Give it away', lines: [PT.toLine(r), ['Stays yours', 'the names you have in it']], warn: PT.toWarn(r), log: { kind: 'name', text: `Give .${t.tld}`, item: `tld ${t.tld}`, goes: true, ...PT.toLog(r) } };
    }, sent: () => { delete s.d.give; redraw('tlds'); } });
}

// ------------------------------------------------------------------ Apps
async function apps(v, a) {
  const s = spot('apps'), n = net(), ips = (await mb('mb_owner', [myAddr()]))?.ips || [], all = (await Promise.all(ips.map((x) => mb('mb_apps', [x.tld, x.ip])))).flat();
  const key = (x) => `${x.tld} ${x.ip} ${x.name.toLowerCase()}`, on = (x) => full(ips.find((y) => ipKey(y) === ipKey(x)) || x);
  count({ names: ips.length, apps: all.length });
  v.innerHTML = `<h2>Your apps <span class="hx">${e(name())}</span></h2><div class="plist">${PT.plus('New app', 'One HTML file is enough')}${H.coming('app ').filter((w) => !all.some((x) => w.item === `app ${key(x)}`)).map((w) => PT.coming(w.title)).join('')}
    ${all.map((x) => PT.row({ key: key(x), title: x.name, sub: H.fate('apps', `app ${key(x)}`)?.busy ? '<span class="going">sending …</span>' : e([x.version && `version ${x.version}`, `on ${on(x)}`].filter(Boolean).join(' · ')), thumb: x.icon || x.cover || x.play })).join('')}</div>`;
  PT.thumbs(v, `mb ${n}`, MF.small);
  return PT.picks(v, a, s, (k) => {
    if (!k) {
      if (!ips.length) { a.innerHTML = `${PT.head('New app')}${PT.empty('An app lives on one of your names. Get a name first.', 'Get a name', 'name')}`; PT.does(a, { name: () => go('names') }); return true; }
      a.innerHTML = `${PT.head('New app')}<div class="fo"></div>`;
      U.form(at(a, '.fo'), { net: n, ips, s, sent: () => redraw('apps', 'files') });
      return true;
    }
    const x = all.find((y) => key(y) === k), f = H.fate('apps', `app ${k}`);
    if (!x) return false;
    a.innerHTML = `${PT.head(x.name, x.version || '')}<div class="shot" data-keep="${e(`app ${n} ${x.txid}`)}"></div>${x.about ? `<p class="brk">${e(x.about)}</p>` : ''}<div class="kv"><b>On</b><span>${xa(`ip/${x.ip}.${x.tld}`, e(on(x)))}</span>${[['Genre', x.genre], ['Players', x.players], ['Asks for', (x.rights || []).join(', ') || 'nothing']].filter((r) => r[1]).map(([t, y]) => `<b>${t}</b><span>${e(y)}</span>`).join('')}
      <b>Files</b><span>${[['play page', x.play], ['cover', x.cover], ['icon', x.icon]].filter((r) => r[1]).map(([t, id]) => xa(`inscription/${id}`, t)).join(' · ')}</span></div>${f?.busy ? PT.fateLine(n, f) : ''}<div class="dd"></div>`;
    MF.show(at(a, '.shot'), x.cover || x.play).catch(() => {});
    PT.deeds(at(a, '.dd'), s, [{ k: 'new', t: 'New version', draw: (el) => U.form(el, { net: n, ips, s, app: x, sent: () => redraw('apps', 'files') }) }]);
    return true;
  });
}

// ------------------------------------------------------------------ Protokoll
/** Wie lange die TLD-Preise noch gelten (rules.rs price, Nutzer 2026-12-25): bis einschliesslich Block `until`, danach ist jede
 *  TLD kostenlos. Ein Claim von jetzt steht fruehestens im naechsten Block. null = keine Aktivierung oder ein Knoten ohne Ablauf */
function term(st) {
  const a = st?.activation, now = Math.max(st?.tip ?? 0, st?.height ?? 0);
  if (!a?.until) return null;
  const left = a.until - now;   // so viele Bloecke mit Preis kommen noch
  return { until: a.until, left, over: left < 1, soon: left < (a.until - a.since) / 12 };
}
const untilText = (t) => (t.over ? `ended with block ${t.until}: a TLD costs only the network fee` : `hold until block ${t.until} (${times(t.left, 'block')} left), then a TLD costs only the network fee`);
const feeSteps = (fee, prices) => [{ cmd: { cmd: 'setFees', fee, prices } }];

const renewed = new Map();   // Kette -> `since` der Preise, deren Erneuerung schon gesendet ist
/** Etwa die letzten 30 Tage und nach dem Ende der Preise: erneuern. Nur fuer den Protokoll-Besitzer, gesendet wird nur auf Klick */
export async function renewCard(el, named) {
  const n = X.chain(), has = NETS.includes(n), st = has ? await mb('mb_status') : null, a = st?.activation, t = term(st), me = has ? myAddr() : null;
  const show = !!t && (t.soon || t.over) && (me ? me === a.owner : await named());
  if (X.chain() !== n) return;
  if (!show) { el.innerHTML = ''; return; }
  const sent = renewed.get(n) === a.since;
  el.innerHTML = `<div class="box" id="mbrn"><h2>TLD prices <span class="hx">${e(name())}</span></h2>
    <p>${t.over ? `They ended with block ${e(t.until)}. Every TLD costs only the network fee until you renew them.` : `They end with block ${e(t.until)}, in ${times(t.left, 'block')}. After that every TLD costs only the network fee.`}</p>
    <p class="muted small">Only you see this card. Renewing sends the same prices and the same fee address again; they hold for another year from the block it is in. To change them: tab MoonBrix, Protocol.</p>
    ${sent ? '<p class="msg wait">Sent. The new year starts with its block.</p>' : '<div class="row"><button type="button" id="rngo">Renew</button></div>'}</div>`;
  const box = at(el, '#mbrn');
  if (!sent) at(box, '#rngo').onclick = () => F.busy(() => renew(box, n, a)).then((r) => r && renewCard(el, named)).catch((err) => X.msg(box, err.message));
}
async function renew(box, n, a) {
  if (!await X.unlock(box)) return false;
  if (n !== 'kot') await X.loadParams();
  if (X.chain() !== n) return false;
  if (myAddr() !== a.owner) throw new Error(`Only the protocol owner can renew them: ${a.owner}`);
  await X.checkDust(n, a.fee, a.prices, unit());
  const r = await ST.run(n, box, feeSteps(a.fee, a.prices), { what: `Renew the TLD prices on ${name()}?`, lines: [['Fee address', a.fee], ...X.priceLines(a.prices, unit()), ['They hold', 'one year from the block this is in']] });
  if (!r) return false;
  renewed.set(n, a.since);
  return true;
}

async function proto(v, a) {
  const st = await mb('mb_status'), x = st?.activation, t = term(st), s = spot('proto');
  v.innerHTML = `<h2>MoonBrix on ${e(name())}</h2>${x ? `<div class="kv"><b>Active since</b><span>block ${e(x.h)}</span><b>Protocol owner</b><span class="mono brk">${e(x.owner)}</span>
    <b>Fee address</b><span class="mono brk">${e(x.fee)}</span>${X.priceLines(x.prices || [], unit()).map(([k, p]) => `<b>${e(k)}</b><span>${e(p)}</span>`).join('')}
    ${t ? `<b>Prices</b><span>${e(untilText(t))}</span>` : ''}${x.message ? `<b>Message</b><span class="brk">${e(x.message)}</span>` : ''}<b>Activation</b><span class="mono brk">${xa(`tx/${x.txid}`, e(x.txid))}</span></div>` : '<p class="muted">MoonBrix is not activated on this chain yet.</p>'}
    <p class="muted small">Up to ${e(KIT.fmt(st?.build?.opreturn_max || 0))} bytes per OP_RETURN, ${e(st?.build?.opreturn_count)} per transaction${st?.build?.taproot ? '; larger commands go in a Taproot envelope' : ''}. Read up to block ${e(KIT.fmt(st?.height || 0))}.</p>`;
  if (!x || x.owner !== myAddr()) { a.innerHTML = '<p class="muted">The fees are set by the protocol owner.</p>'; return null; }
  const d = PT.draft(s, 'fees'), n = net();
  a.innerHTML = `${PT.head('Change the fees')}<div class="ff">${X.feeFields(x.fee, x.prices, unit())}</div><div class="ft"></div>${t ? '<p class="muted small">Every change starts a new year, also with the same prices.</p>' : ''}`;
  PT.foot(at(a, '.ft'), { id: 'feego', net: n, d, by: X.acct(), button: () => 'Set the fees',
    make: async (still) => {
      if (still) return null;   // nichts davon wird vorab gebaut: das schickt nur sein Klick
      const { fee, prices } = X.readFees(at(a, '.ff'));
      await X.checkDust(n, fee, prices, unit());
      return { steps: feeSteps(fee, prices), what: `Set the MoonBrix fees on ${name()}?`, lines: [['Fee address', fee], ...X.priceLines(prices, unit())] };
    }, sent: () => redraw('proto') });
  return null;
}
