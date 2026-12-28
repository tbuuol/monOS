// MoonBrix-Werkzeuge im Wallet (Nutzer 2026-12-19: "aehnlich den Omni- und Ord-Tools"). Seit 2026-12-20 auch auf
// Litecoin Testnet4 und Litecoin (Nutzer: fuer alle, die Kette folgt der Wallet-Kette): dort ist der Absender die
// Native-SegWit-Adresse des Kontos, gesendet ueber upload.js sendCmd (OP_RETURN oder Taproot-Umschlag).
// Mitte = Ansicht (Names, TLDs, Tokens, Files, Apps, Protocol), rechts = Aktionen des Reiters. Jede Aktion ist EIN
// MoonBrix-Befehl in einer Transaktion (Spec: ein Befehl je Transaktion), gesendet ueber mbSend aus app.js (bauen,
// pruefen, Gebuehr in zwei Durchlaeufen, Bestaetigung, signieren). Gesendet wird nur auf Klick.
//
// Einfacher Name (Nutzer 2026-12-19): Name eingeben -> auf der oeffentlichen TLD "lwq" die naechste freie IP
// ab 1.0.0.1 claimen (9), nach dem Block der IP den Namen geben (11). Grenze 1 IP je Adresse (MoonBrix-Vorgabe).
//
// Accounts (Website-Plan Paket 4): Namen, TLDs, Dateien, Apps und neue Token gehoeren dem Wallet und liegen auf Account 1. Token und
// NFTs halten, verschicken und handeln kann jeder Account fuer sich: dafuer bekommt mbtoken.js den offenen.

import * as U from './upload.js?v=22';
import * as T from './ordtx.js?v=3';
import * as K from './mbtoken.js?v=5';
import * as KIT from './kit.js?v=3';
import * as MB from './moonbrix.js?v=7';

let X = null;
export function setup(ctx) {
  X = ctx;
  // Token, NFTs und DEX (mbtoken.js) mit den Helfern von hier
  K.setup(ctx, { net, kot, unit, unitOn, name: () => NETS[net()], mb, on, myAddr: openAddr, mainAddr: myAddr, addrOn, target, toScript,
    send: (box, c, what, lines, opts) => send(box, c, what, lines, { by: X.pot(), ...opts }), sendOn, field, btn, val, showInscription, xa, feeHere, refusal: U.refusal,
    redraw: (s) => { panes.forEach((p, k) => { if (p.h && k.endsWith(` ${s}`)) p.h = -1; }); if (sub === s) tick(true); }, busy: working });
}

/** Die MoonBrix-Kette der Werkzeuge: die Wallet-Kette, wenn MoonBrix dort laeuft, sonst Kotia */
// BTC und tBTC: bis zur Aktivierung zeigt app.js den Reiter nur dem Konto, das aktiviert (Nutzer 2026-12-25)
export const NETS = { kot: 'Kotia', ltctest: 'Litecoin Testnet4', ltc: 'Litecoin', btctest: 'Bitcoin Testnet4', btc: 'Bitcoin' };
const net = () => (NETS[X.chain()] ? X.chain() : 'kot');
const kot = () => net() === 'kot';
const cpOf = (n) => (X.chainParams()?.chains || []).find((c) => c.chain === n) || null;
const unitOn = (n) => (n === 'kot' ? X.HU : cpOf(n)?.unit || n), unit = () => unitOn(net());
const coin = (v) => (kot() ? X.pep(v) : `${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')}`);
function ready() {
  U.setup({ api: X.api, esc: X.esc, msg: X.msg, toast: X.toast, confirmCard: X.confirmCard, unlock: X.unlock, mbSend: X.mbSend, acct: X.acct, accountRow: X.accountRow, chainParams: X.chainParams });
}

// Der Gebuehrensatz fuer alle MoonBrix-Befehle einer Kette (Nutzer 2026-12-25 und 26, seitdem auch auf Kotia): vorausgefuellt mit
// dem Vorschlag fuer den naechsten Block, frei aenderbar; ein eigener Wert bleibt bis zum Neuladen
const rates = new Map();   // Kette -> was der Nutzer selbst eingetragen hat
/** Der selbst gewaehlte Satz auf `n`, sonst undefined (dann gilt der Vorschlag) */
export function rateOf(n) { return rates.has(n) ? KIT.rateIn(rates.get(n), KIT.lastLevel(n)) : undefined; }
/** Die Gebuehr fuer den naechsten Vorgang hier (kit.js feeFor) */
function feeHere() { const r = rateOf(net()); return r ? { rate: r, own: true } : {}; }
function rateBox() {
  const n = net(), el = document.createElement('div');
  el.className = 'box';
  el.id = 'mbrate';
  el.innerHTML = `<label for="mbr">Network fee for every action here (sat/vByte)</label><div class="inrow"><input id="mbr" inputmode="decimal" autocomplete="off" spellcheck="false" value="${e(rates.get(n) || '')}"><button type="button" class="link hidden" id="mbruse">Use suggestion</button></div><p class="muted small" id="mbrh">Loading the fee level …</p>`;
  KIT.feeField({ input: el.querySelector('#mbr'), hint: el.querySelector('#mbrh'), use: el.querySelector('#mbruse'), chain: n, changed: (v) => { if (v) rates.set(n, v); else rates.delete(n); } });
  return el;
}
/** Die eigene Adresse auf der Kette, von Account 1 (`openAddr`: vom offenen): Kotia = der Account; sonst seine SegWit-Adresse; null,
 *  solange die Seite gesperrt ist oder die Kettenparameter fehlen */
const myAddr = () => addrOn(net()), openAddr = () => addrOn(net(), X.pot());
function addrOn(n, by = X.acct()) {
  if (n === 'kot') return by?.address || null;
  if (!by || !cpOf(n)) return null;
  ready();
  return U.senderOn(n, by);
}

export const PUBLIC_TLD = 'lwq';   // Nutzer 2026-12-19: die oeffentliche TLD von LiteWorlds ist .lwq
const SUBS = [['names', 'Names'], ['tlds', 'TLDs'], ['tok', 'Tokens'], ['nft', 'NFTs'], ['dex', 'DEX'], ['files', 'Files'], ['apps', 'Apps'], ['proto', 'Protocol']];
let sub = 'names';
let selTld = PUBLIC_TLD;
let selIp = '';   // "tld ip" fuer Files

const e = (s) => X.esc(s);
// Der MoonBrix-Explorer der Box (Nutzer 2026-12-25): Namen, Token, Adressen und Transaktionen, in einem neuen Tab (die Wallet bleibt offen)
const XPL = { kot: '', ltctest: '/tltc', ltc: '/ltc', btctest: '/tbtc', btc: '/btc' };
const xa = (path, html) => `<a href="${e(`/moonbrix-explorer${XPL[net()]}/${path}`)}" target="_blank" rel="noopener">${html}</a>`;
/** Eine IP als Verweis: `x` = {ip, tld} */
const xip = (x, html) => xa(`ip/${x.ip}.${x.tld}`, html);
const mb = (m, p = []) => on(net(), m, p);
const on = (n, m, p = []) => X.mb(m, p, n === 'kot' ? undefined : n);
const ipNum = (s) => s.split('.').reduce((a, x) => a * 256 + Number(x), 0);
const ipText = (n) => [24, 16, 8, 0].map((b) => Math.floor(n / 2 ** b) % 256).join('.');
const okName = (s) => /^[a-z0-9_-]{1,32}$/.test(s);
const okTld = (s) => /^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$/.test(s);
const field = (id, label, attrs = '') => `<label for="${id}">${e(label)}</label><input id="${id}" autocomplete="off" autocapitalize="none" spellcheck="false" ${attrs}>`;
const btn = (id, t, cls = '') => `<div class="row"><button type="button" class="${cls}" id="${id}">${e(t)}</button></div>`;
const val = (box, id) => box.querySelector(`#${id}`).value.trim();

/** Ziel (name.tld oder Adresse) -> Adresse auf der Kette; ein Name gilt auf DIESER Kette (MoonBrix dort) */
async function target(raw) {
  if (kot()) return X.kotAddress(raw);
  const t = String(raw || '').trim();
  if (!t) throw new Error(`Please enter a name.tld or a ${NETS[net()]} address.`);
  const m = /^(.+)\.([a-z0-9-]+)$/.exec(t.toLowerCase());
  if (m) {   // eine Adresse hat keinen Punkt
    const ip = await mb('mb_ip', [m[2], m[1]]);
    if (!ip?.owner) throw new Error(`${t} does not exist on ${NETS[net()]}.`);
    return ip.owner;
  }
  T.scriptOf(cpOf(net()), t);
  return t;
}

/** Dasselbe Ziel als Skript: so steht es im Befehl (Feld `to`, Nutzer 2026-12-25) */
async function toScript(addr) {
  if (kot()) return X.p2pkhScript(addr);
  await X.loadParams();
  return T.scriptOf(cpOf(net()), addr);
}

// Vorgaenge, die gerade in einem Kasten dieses Reiters laufen (Rueckfrage, Senden, Meldungen): solange zeichnet ihn niemand neu
let flows = 0;
async function working(f) { flows += 1; try { return await f(); } finally { flows -= 1; } }

/** Einen Befehl ohne eigene Meldung senden (zweiter Schritt des Name-Claims) -> {txid} oder null */
async function sendRaw(box, c, opts) {
  if (kot()) return X.mbSend(box, c, opts);
  await X.loadParams();
  ready();
  const txid = await U.sendCmd(net(), box, c, '', [], opts);
  return txid ? { txid } : null;
}

/** Einen Befehl auf einer bestimmten Kette senden, auch wenn gerade eine andere offen ist (Zahlung im DEX) -> txid oder null */
async function sendOn(n, box, c, what, lines, opts) {
  if (!await X.unlock(box)) return null;
  if (n !== 'kot') await X.loadParams();
  ready();
  return await U.sendCmd(n, box, c, what, lines, opts) || null;
}

/** Einen Befehl senden; ok -> Meldung, und der Kasten faengt wieder leer an. `opts`: pay, parent, warn, fee, by (sonst Account 1), log (moonbrix.js entry) */
async function send(box, c, what, lines, opts = {}) {
  return working(async () => {
    try {
      const fee = opts.fee || feeHere();
      let r;
      ready();
      if (kot()) r = await X.mbSend(box, c, { what, lines, ...opts, fee });
      else {
        if (!await X.unlock(box)) return null;
        await X.loadParams();
        const txid = await U.sendCmd(net(), box, c, what, lines, { ...opts, fee });
        r = txid ? { txid } : null;
      }
      if (r) {
        X.toast(`${what.replace(/\?$/, '')} – sent. ${KIT.arrival(fee.rate, fee.level, 'It counts')}`);
        X.msg(box, '', 'muted');
        if (box.classList.contains('box')) KIT.clear(box);
      }
      return r;
    } catch (err) { X.msg(box, err.message); return null; }
  });
}


// ------------------------------------------------------------------ einfacher Name (auch fuer die Names-Box links)
/** Die naechste freie IP ab 1.0.0.1 in `tld` (mb_tld liefert alle IPs der TLD) */
export async function nextFreeIp(tld) {
  const t = await mb('mb_tld', [tld]);
  if (!t) throw new Error(`.${tld} does not exist yet.`);
  const taken = new Set((t.ips || []).map((x) => ipNum(x.ip)));
  for (let n = ipNum('1.0.0.1'); n < ipNum('255.255.255.255'); n++) if (!taken.has(n)) return ipText(n);
  throw new Error(`.${tld} is full.`);
}

// Ein Claim, der auf seinen Block wartet (Nutzer 2026-12-24: IP + Name in einem Rutsch): {net, addr, name, ip, at}. Solange er
// laeuft, zeigen Names-Box und Reiter das an und nehmen keinen zweiten an; mit dem Block zeichnet X.named() alles neu
let wait = null, waitTimer = null;
const CLAIM_EVERY = 10e3, CLAIM_MOST = 3600e3;
const fullName = (w) => `${w.name}.${PUBLIC_TLD}`;
/** Der wartende Claim dieses Kontos auf `on` (sonst null) */
export function claiming(on = net()) { return wait && wait.net === on && wait.addr === addrOn(on) ? wait : null; }
export const claimText = (w) => `${fullName(w)} is on its way – yours with the next block (IP ${w.ip}).`;
function watchClaim(w) {
  clearTimeout(waitTimer);
  wait = w;
  waitTimer = setTimeout(() => claimTick(w).catch(() => {}).then(() => { if (wait === w) watchClaim(w); }), CLAIM_EVERY);
}
function claimEnd(text, kind) { clearTimeout(waitTimer); wait = null; X.toast(text, kind); X.named(); }
async function claimTick(w) {
  if (wait !== w) return;
  if (!X.acct() || Date.now() - w.at > CLAIM_MOST) { clearTimeout(waitTimer); wait = null; if (X.acct()) X.named(); return; }
  const ask = (x) => X.mb('mb_ip', [PUBLIC_TLD, x], w.net === 'kot' ? undefined : w.net);
  const v = await ask(w.ip);
  if (wait !== w || !v) return;
  if (v.owner !== w.addr) return claimEnd(`${w.ip}.${PUBLIC_TLD} went to someone else in the same block – please get your name again.`, 'err');
  if (v.name === w.name) return claimEnd(`${fullName(w)} is yours.`, 'ok');
  const other = await ask(w.name);
  if (wait === w && other && other.owner !== w.addr) claimEnd(`${fullName(w)} went to someone else. ${w.ip}.${PUBLIC_TLD} is yours: pick another name.`, 'err');
}

/** Name eingeben -> freie IP auf .lwq claimen und im selben Block benennen. `box` bekommt die Meldungen.
 *  `opts` (nur Kotia, ganz neues Wallet): `coins` {amount, get()} holt vorher die Coins vom Faucet, alles in einem Block und mit einer
 *  Bestaetigung; `parent`: die eigene Zahlung, die noch auf ihren Block wartet und schon bezahlen soll */
export async function claimName(box, raw, onNet, opts = {}) {
  const was = X.chain;
  if (onNet !== undefined) X.chain = () => onNet;   // die Namen-Box links meint immer Kotia
  let going = false;
  try { going = await claimNow(box, raw, opts); } finally { X.chain = was; }
  if (going) X.named();
}
/** Ein Name in einem Rutsch sind zwei Zahlungen (mit dem Faucet drei), und die zweite geht ohne Frage hinaus: solange kann niemand
 *  das Wallet wechseln, sonst bezahlte sie das falsche */
const claimNow = (...a) => working(async () => { X.setBusy(true); try { return await claimOn(...a); } finally { X.setBusy(false); } });
/** -> true, wenn ein Claim jetzt auf seinen Block wartet */
async function claimOn(box, raw, { coins = null, parent = '' } = {}) {
  const name = String(raw || '').trim().toLowerCase();
  if (!okName(name)) return X.msg(box, 'A name has 1–32 of a–z, 0–9, - and _.');
  const now = claiming();
  if (now) return X.msg(box, claimText(now), 'wait');
  const me = myAddr();
  if (!me) return X.msg(box, `Unlock the page first: your ${NETS[net()]} address comes from your keys.`);
  const [t, taken, mine] = await Promise.all([mb('mb_tld', [PUBLIC_TLD]), mb('mb_ip', [PUBLIC_TLD, name]), mb('mb_owner', [me])]);
  if (!t) return X.msg(box, `.${PUBLIC_TLD} does not exist yet – the TLD must be claimed first (tab TLDs).`);
  if (taken) return X.msg(box, `${name}.${PUBLIC_TLD} is taken.`);
  const have = (mine?.ips || []).find((x) => x.tld === PUBLIC_TLD);
  let ip = have?.ip;
  if (have && have.name) {
    // schon eine IP auf .liteworlds (Grenze 1): nur umbenennen
    if (!await send(box, { cmd: 'ipName', tld: PUBLIC_TLD, ip, name }, `Rename ${have.name}.${PUBLIC_TLD} to ${name}.${PUBLIC_TLD}?`, [['IP', `${ip}.${PUBLIC_TLD}`], ['New name', `${name}.${PUBLIC_TLD}`]])) return;
    return X.msg(box, `${name}.${PUBLIC_TLD} – yours with the next block.`, 'ok');
  }
  if (!ip) {
    // beide Befehle sofort: das Benennen gibt das Wechselgeld des Claims aus und steht im Block direkt dahinter
    // (Spec: Befehle gelten in der Reihenfolge der Transaktionen) -> Neuladen verliert nichts (Nutzer 2026-12-19)
    ip = await nextFreeIp(PUBLIC_TLD);
    const fee = feeHere(), log = { group: `name ${net()} ${ip} ${Date.now()}`, text: `Get ${name}.${PUBLIC_TLD}`, sum: true };   // beides gilt fuer beide
    const r = coins ? await withCoins(box, name, ip, fee, coins, log)
      : await send(box, { cmd: 'ipClaim', tld: PUBLIC_TLD, ip }, `Get ${name}.${PUBLIC_TLD}?`,
        [['Transaction 1', `claim the free IP ${ip}.${PUBLIC_TLD}`], ['Transaction 2', `name it “${name}” – sent right after this one without asking again (about the same fee), both in the same block`]], { fee, parent, log });
    if (!r || !r.txid) return;
    const w = { net: net(), addr: me, name, ip, at: Date.now() };
    watchClaim(w);
    try {
      // auf tLTC/LTC genauso (Nutzer 2026-12-20): das Benennen gibt das Wechselgeld des Claims aus
      if (!await sendRaw(box, { cmd: 'ipName', tld: PUBLIC_TLD, ip, name }, { parent: r.txid, ask: false, fee, log })) throw new Error('not sent');
      return true;
    } catch (err) {
      clearTimeout(waitTimer); wait = null;
      X.msg(box, `${ip}.${PUBLIC_TLD} is being claimed, but naming it failed (${err.message}). After the next block enter the name again: only the name is sent then.`);
    }
    return;
  }
  X.msg(box, '', 'muted');
  if (await send(box, { cmd: 'ipName', tld: PUBLIC_TLD, ip, name }, `Name ${ip}.${PUBLIC_TLD} “${name}”?`, [['IP', `${ip}.${PUBLIC_TLD} → ${name}.${PUBLIC_TLD}`]])) {
    X.msg(box, `${name}.${PUBLIC_TLD} – yours with the next block.`, 'ok');
  }
}

/** Coins vom Faucet holen und mit ihnen gleich die IP claimen: das Wechselgeld bezahlt danach den Namen -> {txid} des Claims oder null */
async function withCoins(box, name, ip, fee, coins, log) {
  const one = { cmd: 'ipClaim', tld: PUBLIC_TLD, ip }, full = `${name}.${PUBLIC_TLD}`;
  const size = [one, { cmd: 'ipName', tld: PUBLIC_TLD, ip, name }].reduce((a, c) => a + 210 + MB.encode(c).length, 0);   // je Transaktion ein Eingang
  await KIT.feeFor(net(), fee);
  for (let ok = 'again'; ok === 'again';) {
    const cost = Math.ceil(size * fee.rate);
    if (cost + 1e6 > coins.amount) throw new Error('The network fee is too high for the free coins.');
    ok = await KIT.askFee(fee, (f) => X.confirmCard(box, `Get ${full} for free?`, [['You get', `${coin(coins.amount)} ${unit()} from the faucet`], ['Your name', `${full} (IP ${ip})`],
      ['Fee', `about ${coin(cost)} ${unit()} for two transactions, paid from these coins`], ['Left for you', `about ${coin(coins.amount - cost)} ${unit()}`]], 'Get it free', { fee: f }));   // ohne die rote Echtgeld-Warnung: bezahlt wird nur aus dem Geschenk
    if (!ok) return null;
  }
  X.msg(box, 'Getting your free coins …', 'wait');
  const got = await coins.get();
  X.msg(box, 'Your coins are on their way. Requesting your name …', 'wait');
  for (let n = 1; ; n++) {
    try { return await sendRaw(box, one, { parent: got.txid, ask: false, fee, log }); } catch (err) {
      if (n < 4 && /not in the mempool/.test(err.message)) { await new Promise((r) => { setTimeout(r, 1500); }); continue; }   // der Knoten hat die Zahlung noch nicht einsortiert
      throw new Error(`Your ${coin(coins.amount)} ${unit()} are on their way, but the name could not be requested yet (${err.message}). Enter it again after the next block.`);
    }
  }
}

// ------------------------------------------------------------------ Reiter
// Jeder Unterreiter hat zwei Kaesten: `v` (Mitte) und `a` (rechts). Sie bleiben je Kette, Adresse und Unterreiter stehen, samt
// Getipptem: wer zurueckkommt, sieht sofort den letzten Stand (LW3). `h`: der Block, aus dem er stammt.
const panes = new Map();
let cur = null;                     // was gerade offen ist: {view, act, p, fn}
let asking = false, queued = false;
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { panes.clear(); rates.clear(); renewed.clear(); cur = null; clearTimeout(waitTimer); wait = null; selTld = PUBLIC_TLD; selIp = ''; fileAt = ''; K.forget(); }
/** Den offenen Reiter "Names" auffrischen (ein Claim ist unterwegs oder fertig) */
export function namesRefresh() { if (sub === 'names') tick(true); }

const onTouch = matchMedia('(pointer: coarse)');
/** Darf der offene Unterreiter gerade neu gezeichnet werden? Nicht, solange dort etwas laeuft oder gefragt wird, und am Handy
 *  nicht, solange die Tastatur offen ist */
function free(c) {
  if (flows || U.working() || [c.view, c.act].some((x) => x.querySelector('.ask'))) return false;
  const on = document.activeElement;
  return !(onTouch.matches && /^(INPUT|TEXTAREA)$/.test(on?.tagName || '') && (c.view.contains(on) || c.act.contains(on)));
}
/** Der Takt der Seite (alle 15 s, D1): steht ein neuer Block da, holt der offene Unterreiter seine Daten und tauscht nur, was
 *  anders ist. `now`: gleich, ohne nach dem Block zu fragen */
export async function tick(now = false) {
  const c = cur;
  if (!c || !c.view.isConnected || c.view.classList.contains('hidden')) return;
  if (asking) { queued ||= now; return; }
  if (!c.p.h || !free(c)) { if (now && c.p.h) c.p.h = -1; return; }   // spaeter: der naechste Takt holt es nach
  asking = true;
  try {
    const h = (await mb('mb_status'))?.height;
    if (cur !== c || (!now && (h == null || h === c.p.h))) return;
    const got = await KIT.renew([c.p.v, c.p.a], (v, a) => c.fn(v, a, true), () => cur === c && free(c));
    if (got) { [c.p.v, c.p.a] = got; c.p.h = h || -1; } else c.p.h = -1;
  } catch { /* der Knoten antwortet gerade nicht: beim naechsten Mal */ } finally {
    asking = false;
    if (queued) { queued = false; tick(true); }
  }
}
/** In diesem Unterreiter etwas anderes ansehen; eine offene Rueckfrage ist damit abgebrochen */
function look(b) {
  b?.parentNode.querySelectorAll('.on').forEach((x) => x.classList.remove('on'));
  b?.classList.add('on');
  if (!cur) return;
  [cur.view, cur.act].forEach((x) => x.querySelectorAll('.ask').forEach((d) => d.remove()));
  setTimeout(() => tick(true));
}

export function draw(view, act) {
  if (!kot() && !myAddr()) {
    cur = null;
    // entsperrt, nur die Kettenparameter fehlen noch: laden und dann zeichnen (Ladezeiten, Nutzer 2026-12-26)
    if (X.acct() && !cpOf(net())) {
      const n = net();
      view.innerHTML = '<p class="muted">Loading …</p>'; act.innerHTML = '';
      X.loadParams().then(() => { if (view.isConnected && !cur && net() === n && cpOf(n)) draw(view, act); }, () => {});
      return;
    }
    view.innerHTML = `<h2>MoonBrix on ${e(NETS[net()])}</h2><p class="muted">Unlock the page: your ${e(NETS[net()])} address comes from your keys.</p>`;
    act.innerHTML = '';
    return;
  }
  view.innerHTML = `<div class="chips" id="mbsub">${SUBS.map(([k, t]) => `<button type="button" data-s="${k}" class="${k === sub ? 'on' : ''}">${t}</button>`).join('')}</div>`;
  view.querySelectorAll('[data-s]').forEach((b) => { b.onclick = () => { sub = b.dataset.s; draw(view, act); }; });
  const fn = { names, tlds, tok: K.tokens, nft: K.nfts, dex: K.dex, files, apps, proto }[sub], each = ['tok', 'nft', 'dex'].includes(sub), key = `${net()} ${each ? openAddr() : myAddr()} ${sub}`;
  if (!kot()) X.loadParams().catch(() => {});
  const old = panes.get(key)?.h ? panes.get(key) : null, p = old || { v: document.createElement('div'), a: document.createElement('div'), h: 0 };
  panes.set(key, p);
  cur = { view, act, p, fn };
  if (!each && X.pot().n) {   // ein anderer Account ist offen: was hier steht, gehoert dem Wallet
    view.insertAdjacentHTML('beforeend', '<p class="muted small">Names, TLDs, files and apps belong to the whole wallet. They live on Account 1, and it pays for them.</p>');
  }
  view.append(p.v);
  act.replaceChildren(...(sub === 'proto' ? [] : [rateBox()]), p.a);
  if (old) return tick();
  p.v.innerHTML = '<p class="muted">Loading …</p>';
  const h = mb('mb_status').then((s) => s?.height || -1, () => -1);
  // antwortet der Knoten nicht, steht das da, und der Takt versucht es wieder
  fn(p.v, p.a, false).then(() => h, (err) => { p.v.innerHTML = `<p class="msg err">${e(err.message)}</p>`; p.a.innerHTML = ''; return -1; })
    .then((x) => { KIT.remember(p.v); KIT.remember(p.a); p.h = x; });
}

// ---- Names
async function names(v, act) {
  const m = await mb('mb_owner', [myAddr()]) || {};
  const ips = m.ips || [], now = claiming();
  v.innerHTML = `<h2>Your names <span class="hx">${e(NETS[net()])}</span></h2>${m.shown ? `<p class="name">${e(m.shown)}</p><p class="muted small">Shown name: the IP you have held the longest.</p>` : '<p class="muted">No IP yet.</p>'}
    ${ips.length ? `<table class="tbl"><tr><th>Name</th><th>IP</th></tr>${ips.map((x) => `<tr><td><b>${x.name ? xip(x, e(`${x.name}.${x.tld}`)) : '–'}</b></td><td class="mono">${xip(x, `${e(x.ip)}.${e(x.tld)}`)}</td></tr>`).join('')}</table>` : ''}`;
  const own = ips.map((x) => `<option value="${e(x.tld)} ${e(x.ip)}">${e(x.name ? `${x.name}.${x.tld}` : `${x.ip}.${x.tld}`)}</option>`).join('');
  act.innerHTML = `<div class="box" id="mbn1"><h2>Get a name</h2><p class="muted small">Just your name: a free IP on .${PUBLIC_TLD} is claimed for you and named – two transactions, one confirmation, the same block.</p>
      <div class="inrow"><input id="nn" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="your name"><span class="muted">.${PUBLIC_TLD}</span></div>
      <p class="msg ${now ? 'wait' : 'muted'} small" id="nnm">${now ? e(claimText(now)) : ''}</p>${btn('nngo', 'Get this name')}</div>
    <div class="box" id="mbn2"><h2>Claim a certain IP</h2>${field('ipx', 'IP and TLD', 'placeholder="e.g. 10.0.0.1.moon"')}${btn('ipxgo', 'Claim', 'alt')}</div>
    ${ips.length ? `<div class="box" id="mbn3"><h2>Your IPs</h2><label for="ips">IP</label><select id="ips">${own}</select>
      ${field('ipn', 'New name (empty = remove the name)')}${btn('ipngo', 'Set name', 'alt')}
      ${field('ipt', 'Give to (name.tld or address)')}${btn('iptgo', 'Give the IP', 'alt')}
      <p class="muted small">Giving moves the IP with its name, folders, files, properties and apps.</p></div>` : ''}`;
  let t = null;
  const nn = act.querySelector('#nn'), nnm = act.querySelector('#nnm');
  nn.oninput = () => {
    clearTimeout(t);
    const s = nn.value.trim().toLowerCase();
    if (!s) { nnm.textContent = ''; return; }
    if (!okName(s)) { nnm.className = 'msg err small'; nnm.textContent = '1–32 of a–z, 0–9, - and _'; return; }
    t = setTimeout(async () => {
      try {
        const [tl, ip] = await Promise.all([mb('mb_tld', [PUBLIC_TLD]), mb('mb_ip', [PUBLIC_TLD, s])]);
        nnm.className = `msg ${!tl || ip ? 'err' : 'ok'} small`;
        nnm.textContent = !tl ? `.${PUBLIC_TLD} does not exist yet (tab TLDs)` : ip ? `${s}.${PUBLIC_TLD} is taken` : `${s}.${PUBLIC_TLD} is free ✓`;
      } catch (err) { nnm.className = 'msg err small'; nnm.textContent = err.message; }
    }, 350);
  };
  act.querySelector('#nngo').onclick = () => claimNow(act.querySelector('#mbn1'), nn.value).then((going) => { if (going) X.named(); }, (err) => X.msg(act.querySelector('#mbn1'), err.message));
  act.querySelector('#ipxgo').onclick = async () => {
    const box = act.querySelector('#mbn2'), s = val(box, 'ipx').toLowerCase();
    const m2 = /^(\d{1,3}(?:\.\d{1,3}){3})\.([a-z0-9-]+)$/.exec(s);
    if (!m2) return X.msg(box, 'Write the IP and the TLD, e.g. 10.0.0.1.moon');
    if (await mb('mb_ip', [m2[2], m2[1]]).catch(() => null)) return X.msg(box, `${s} is taken.`);
    send(box, { cmd: 'ipClaim', tld: m2[2], ip: m2[1] }, `Claim ${s}?`, [['IP', s]]);
  };
  if (ips.length) {
    const box = act.querySelector('#mbn3');
    const cur = () => { const [tld, ip] = val(box, 'ips').split(' '); return { tld, ip }; };
    act.querySelector('#ipngo').onclick = () => {
      const { tld, ip } = cur(), name = val(box, 'ipn').toLowerCase();
      if (name && !okName(name)) return X.msg(box, 'A name has 1–32 of a–z, 0–9, - and _.');
      send(box, { cmd: 'ipName', tld, ip, name }, name ? `Name ${ip}.${tld} “${name}”?` : `Remove the name of ${ip}.${tld}?`, [['IP', `${ip}.${tld}`], ['Name', name ? `${name}.${tld}` : '(none)']]);
    };
    act.querySelector('#iptgo').onclick = async () => {
      const { tld, ip } = cur();
      try {
        const to = await target(val(box, 'ipt'));
        send(box, { cmd: 'ipGive', tld, ip, to: await toScript(to) }, `Give ${ip}.${tld} away?`, [['IP', `${ip}.${tld}`], ['To', to]]);
      } catch (err) { X.msg(box, err.message); }
    };
  }
}

// ---- TLDs
async function tlds(v, act) {
  const [all, st] = await Promise.all([mb('mb_tlds'), mb('mb_status')]);
  const me = myAddr();
  if (!all.some((t) => t.tld === selTld)) selTld = all[0]?.tld || PUBLIC_TLD;
  const t = all.length ? await mb('mb_tld', [selTld]) : null;
  v.innerHTML = `<h2>TLDs <span class="hx">${all.length}</span></h2>
    ${all.length ? `<div class="chips">${all.map((x) => `<button type="button" data-t="${e(x.tld)}" class="${x.tld === selTld ? 'on' : ''}">.${e(x.tld)}</button>`).join('')}</div>` : '<p class="muted">No TLD yet.</p>'}
    ${t ? `<div class="kv"><span>TLD</span><span>${xa(`tld/${t.tld}`, `.${e(t.tld)}`)}</span><span>Owner</span><span class="mono brk">${xa(`address/${t.owner}`, e(t.owner))}${t.owner === me ? ' (you)' : ''}</span>
      <span>Who may claim</span><span>${t.mode === 0 ? 'only who is on the list (white list)' : 'everyone not on the list (black list)'}</span>
      <span>IPs per address</span><span>${e(t.limit)}${t.limit === 0 ? ' (closed for others)' : ''}</span>
      <span>List</span><span class="mono brk">${(t.list || []).map(e).join('<br>') || '(empty)'}</span>
      <span>IPs</span><span>${(t.ips || []).length}</span>${t.message ? `<span>Message</span><span>${e(t.message)}</span>` : ''}</div>
      ${(t.ips || []).length ? `<table class="tbl"><tr><th>IP</th><th>Name</th><th>Owner</th></tr>${t.ips.slice(0, 200).map((x) => `<tr><td class="mono">${xip({ ip: x.ip, tld: t.tld }, e(x.ip))}</td><td>${e(x.name || '')}</td><td class="mono small">${xa(`address/${x.owner}`, e(x.owner))}</td></tr>`).join('')}</table>` : ''}` : ''}`;
  v.querySelectorAll('[data-t]').forEach((b) => { b.onclick = () => { selTld = b.dataset.t; look(b); }; });
  const prices = st?.activation?.prices || [], over = term(st)?.over;
  const priceOf = (s) => { if (over) return 0; const p = prices.filter((x) => x[0] <= s.length).sort((a, b) => b[0] - a[0])[0]; return p ? p[1] : null; };
  const mine = t && t.owner === me;
  act.innerHTML = `<div class="box" id="mbt1"><h2>Claim a TLD</h2>${field('tn', 'TLD', `placeholder="e.g. ${PUBLIC_TLD}"`)}
      <label for="tm">Who may claim IPs in it</label><select id="tm"><option value="1">everyone not on the list (black list)</option><option value="0">only who is on the list (white list)</option></select>
      ${field('tmsg', 'Message (optional, stays forever)')}<p class="msg muted small" id="tnm"></p>${btn('tngo', 'Claim the TLD')}
      <p class="muted small">After the claim: 1 IP per address (change below). You yourself may claim any number of IPs in your TLD.</p></div>
    ${mine ? `<div class="box" id="mbt2" data-for="${e(selTld)}"><h2>Manage .${e(selTld)}</h2>
      <label for="tmm">Who may claim</label><select id="tmm"><option value="1" ${t.mode === 1 ? 'selected' : ''}>black list</option><option value="0" ${t.mode === 0 ? 'selected' : ''}>white list</option></select>${btn('tmmgo', 'Set', 'alt')}
      ${field('tl', 'IPs per address (0 = nobody else)', `type="number" min="0" value="${e(t.limit)}"`)}${btn('tlgo', 'Set the limit', 'alt')}
      ${field('tla', 'Address (or name.tld) for the list')}<div class="row"><button type="button" class="alt" id="tlaadd">Add to list</button><button type="button" class="alt" id="tladel">Remove from list</button><button type="button" class="alt" id="tlaclr">Clear list</button></div>
      ${field('tgv', 'Give the TLD to (name.tld or address)')}${btn('tgvgo', 'Give the TLD', 'alt')}</div>` : ''}`;
  const b1 = act.querySelector('#mbt1'), tn = act.querySelector('#tn'), tnm = act.querySelector('#tnm');
  tn.oninput = async () => {
    const s = tn.value.trim().toLowerCase();
    act.querySelector('#tngo').disabled = false;
    if (!s) { tnm.textContent = ''; return; }
    if (!okTld(s)) { tnm.className = 'msg err small'; tnm.textContent = '1–32 of a–z, 0–9, - (not at the start or end)'; return; }
    const p = priceOf(s), taken = all.some((x) => x.tld === s);
    act.querySelector('#tngo').disabled = taken;
    tnm.className = `msg ${taken || p == null ? 'err' : 'ok'} small`;
    tnm.textContent = taken ? `.${s} is taken` : p == null ? 'no price for this length' : (p > 0 ? `.${s} is free ✓ – ${coin(p)} ${unit()} to the MoonBrix fee address` : `.${s} is free ✓ – ${over ? 'the prices have ended, you pay only the network fee' : 'no price'}`);
  };
  act.querySelector('#tngo').onclick = async () => {
    const s = val(b1, 'tn').toLowerCase(), p = priceOf(s), over1000 = new TextEncoder().encode(val(b1, 'tmsg')).length - 1000;
    if (!okTld(s)) return X.msg(b1, 'Not a TLD name.');
    if (over1000 > 0) return X.msg(b1, `The message is too long by ${over1000} (letters like ä count twice).`);
    // Frisch fragen, bevor Geld fliesst: der Preis ist auch weg, wenn die Kette den Claim ablehnt (D2)
    try { if (await mb('mb_tld', [s])) { X.msg(b1, `.${s} is taken. Nothing was paid.`); return tick(true); } } catch (err) { return X.msg(b1, err.message); }
    if (!st?.activation || p == null) return X.msg(b1, 'MoonBrix is not active, or there is no price for this length.');
    // Preis 0: keine Zahlung (ein Ausgang mit 0 Coins waere Dust); Preis zwischen 0 und der Staubgrenze der
    // Gebuehren-Adresse: auf die Grenze anheben, die Regel verlangt nur "mindestens der Preis" (Nutzer 2026-12-20)
    const fa = st.activation.fee;
    let pay = p;
    if (p > 0) {
      try { pay = Math.max(p, await X.dustFor(net(), fa)); } catch (err) { return X.msg(b1, err.message); }
    }
    send(b1, { cmd: 'tldClaim', tld: s, mode: Number(val(b1, 'tm')), message: val(b1, 'tmsg') }, `Claim .${s}?`,
      [['TLD', `.${s}`], ['Price', p > 0 ? `${coin(p)} ${unit()} → ${fa}` : over ? 'free (the prices have ended)' : 'free'], ...(pay > p ? [['Paid', `${coin(pay)} ${unit()} (dust limit of the fee address)`]] : [])],
      { pay: p > 0 ? [{ to: fa, value: pay }] : [], warn: p > 0 ? `If someone else claims .${s} in the same block before you, the price is lost.` : '' });
  };
  if (mine) {
    const b2 = act.querySelector('#mbt2'), tld = selTld;
    act.querySelector('#tmmgo').onclick = () => send(b2, { cmd: 'listMode', tld, mode: Number(val(b2, 'tmm')) }, `Set the list type of .${tld}?`, [['List', val(b2, 'tmm') === '0' ? 'white list' : 'black list']]);
    act.querySelector('#tlgo').onclick = () => {
      const n = Number(val(b2, 'tl'));
      if (!Number.isInteger(n) || n < 0) return X.msg(b2, 'A whole number from 0.');
      send(b2, { cmd: 'ipLimit', tld, limit: n }, `Set the IP limit of .${tld}?`, [['IPs per address', String(n)]]);
    };
    const listCmd = async (cmd, what) => {
      try { const to = await target(val(b2, 'tla')); send(b2, { cmd, tld, to: await toScript(to) }, what, [['Address', to]]); } catch (err) { X.msg(b2, err.message); }
    };
    act.querySelector('#tlaadd').onclick = () => listCmd('listAdd', `Add to the list of .${tld}?`);
    act.querySelector('#tladel').onclick = () => listCmd('listRemove', `Remove from the list of .${tld}?`);
    act.querySelector('#tlaclr').onclick = () => send(b2, { cmd: 'listClear', tld }, `Clear the list of .${tld}?`, [['TLD', `.${tld}`]]);
    act.querySelector('#tgvgo').onclick = async () => {
      try { const to = await target(val(b2, 'tgv')); send(b2, { cmd: 'tldGive', tld, to: await toScript(to) }, `Give .${tld} away?`, [['To', to]]); } catch (err) { X.msg(b2, err.message); }
    };
  }
}

// ---- Files
/** Den Inhalt einer MoonBrix-Inscription in `el` zeigen: Bild, Ton, Film, Text, sonst zum Herunterladen. Eine Seite laeuft im
 *  Sandkasten und erst auf "Show": jeder kann einem ein NFT schicken, das auf eine zeigt (D25). false = es gibt keine mit dieser id auf dieser Kette */
async function showInscription(el, id) {
  const d = await mb('mb_inscription', [id, false]);
  if (!d) return false;
  const url = `/content/${id}`, mime = String(d.mime || '').split(';')[0].trim().toLowerCase(), box = document.createElement('div');
  box.className = 'dbig';
  if (/^(image|audio|video)\//.test(mime)) {
    const x = document.createElement(mime.startsWith('image/') ? 'img' : mime.startsWith('audio/') ? 'audio' : 'video');
    x.className = 'dimg'; x.src = url;
    if (x.tagName === 'IMG') x.alt = d.name || ''; else x.controls = true;
    box.append(x);
  } else if (mime === 'text/html') {
    // eigener leerer Ursprung: die Seite sieht weder diese hier noch ihre Schluessel
    box.innerHTML = '<p class="muted">This is a web page with its own program.</p><button type="button" class="alt">Show</button>';
    box.querySelector('button').onclick = () => {
      const f = document.createElement('iframe');
      f.className = 'mbframe'; f.setAttribute('sandbox', 'allow-scripts'); f.referrerPolicy = 'no-referrer'; f.src = url; f.title = d.name || 'HTML';
      box.replaceChildren(f);
    };
  } else if (/^text\/|json$|javascript$|xml$/.test(mime) && d.size <= 300000) {
    const p = document.createElement('pre');
    p.className = 'dtext'; p.textContent = await (await fetch(url)).text();
    box.append(p);
  } else box.innerHTML = `<p class="muted">${e(d.mime)} cannot be shown here.</p>`;
  el.innerHTML = `<div class="kv"><b>Name</b><span>${e(d.name || '–')}</span><b>Type</b><span>${e(d.mime)}</span><b>Size</b><span>${e(Number(d.size).toLocaleString('en-GB'))} bytes</span>
    <b>Id</b><span class="mono brk small">${xa(`inscription/${id}`, e(id))}</span></div><p class="small"><a href="${url}" download="${e(d.name || id)}">Download</a></p>`;
  el.prepend(box);
  return true;
}

let fileAt = '';   // die gezeigte Datei: "kette tld ip pfad id"
async function files(v, act, quiet) {
  const mine = await mb('mb_owner', [myAddr()]);
  const ips = mine?.ips || [];
  if (ips.length && !ips.some((x) => `${x.tld} ${x.ip}` === selIp)) selIp = `${ips[0].tld} ${ips[0].ip}`;
  const [tld, ip] = ips.length ? selIp.split(' ') : [];
  const list = ips.length ? await mb('mb_files', [tld, ip]) || [] : [];
  v.innerHTML = `<h2>Files</h2>${ips.length ? `<label for="fip">IP</label><select id="fip">${ips.map((x) => `<option value="${e(x.tld)} ${e(x.ip)}" ${`${x.tld} ${x.ip}` === selIp ? 'selected' : ''}>${e(x.name ? `${x.name}.${x.tld}` : `${x.ip}.${x.tld}`)}</option>`).join('')}</select>
    ${list.length ? `<table class="tbl"><tr><th>Path</th><th></th></tr>${list.map((f, i) => `<tr class="${f.file ? 'olink' : ''}" data-i="${i}"><td class="mono">${e(f.path)}${f.file ? '' : '/'}</td><td class="muted small">${f.file ? 'show' : 'folder'}</td></tr>`).join('')}</table>` : '<p class="muted">No folders or files on this IP.</p>'}`
    : '<p class="muted">Folders live on an IP: get one first (tab Names). You can inscribe files without one.</p>'}<div id="fview"></div>`;
  const b2 = () => act.querySelector('#mbf2'), view = v.querySelector('#fview');
  if (ips.length) v.querySelector('#fip').onchange = (ev) => { if (selIp !== ev.target.value) { selIp = ev.target.value; look(); } };
  const nameOfFile = (x) => `${net()} ${selIp} ${x.path} ${x.file}`;
  if (quiet && list.some((x) => x.file && nameOfFile(x) === fileAt)) view.dataset.keep = fileAt;   // steht schon da und zieht mit um
  v.querySelectorAll('[data-i]').forEach((r) => {
    r.onclick = async () => {
      const f = list[Number(r.dataset.i)];
      b2().querySelector('#fp').value = f.path;
      if (!f.file) return X.panel?.('R');   // am Handy sah man vom Pfad rechts nichts (D12)
      view.dataset.keep = fileAt = nameOfFile(f);
      view.innerHTML = '<p class="muted">Loading …</p>';
      try { if (!await showInscription(view, f.file)) view.innerHTML = '<p class="msg err">This file points at an inscription that does not exist.</p>'; } catch (err) { view.innerHTML = `<p class="msg err">${e(err.message)}</p>`; }
    };
  });
  act.innerHTML = `<div class="box" id="mbf1"><h2>Inscribe a file</h2><p class="muted small">Up to ${(U.fileMax(net()) / 1e6).toFixed(1)} MB. Big files are split into parts; you see the whole cost first.</p>
      <input id="ff" type="file">${btn('ffgo', 'Inscribe')}<p class="msg muted small mono brk" id="ffid"></p></div>
    ${ips.length ? `<div class="box" id="mbf2" data-for="${e(`${ip}.${tld}`)}"><h2>On ${e(`${ip}.${tld}`)}</h2>${field('fp', 'Path, e.g. games/run')}
      <div class="row"><button type="button" class="alt" id="fdir">New folder</button><button type="button" class="alt" id="fdel">Delete</button></div>
      ${field('fid', 'Inscription id (for a file)')}${btn('ffile', 'New file at the path', 'alt')}
      ${field('fnew', 'New path (move or rename)')}${btn('fmove', 'Move', 'alt')}</div>` : ''}`;
  act.querySelector('#ffgo').onclick = async () => {
    const box = act.querySelector('#mbf1'), f = box.querySelector('#ff').files[0], go = box.querySelector('#ffgo');
    if (!f) return X.msg(box, 'Pick a file.');
    go.disabled = true;
    await working(async () => { try {
      if (!await X.unlock(box)) return;
      await X.loadParams();
      ready();
      const fee = feeHere();
      const id = await U.putFile(net(), box, { name: f.name, mime: f.type || 'application/octet-stream', data: new Uint8Array(await f.arrayBuffer()) }, `Inscribe ${f.name}?`, fee);
      if (!id) return;
      X.toast(`${f.name} – sent. ${KIT.arrival(fee.rate, fee.level, 'It counts')}`);
      box.querySelector('#ffid').textContent = `id: ${id}`;
      if (act.querySelector('#fid')) act.querySelector('#fid').value = id;
    } catch (err) { X.msg(box, err.message); if (err.begun || !box.isConnected) X.toast(err.message, 'err'); } finally { go.disabled = false; } });
  };
  if (!ips.length) return;
  const box = b2(), on = [['On', `${ip}.${tld}`]];
  const path = (id = 'fp') => { const p = val(box, id).replace(/^\/+|\/+$/g, ''); if (!p) throw new Error(id === 'fp' ? 'Write a path.' : 'Write the new path.'); return p; };
  const go = (id, f) => { act.querySelector(id).onclick = async () => { try { await f(); } catch (err) { X.msg(box, err.message); } }; };
  go('#fdir', () => { const p = path(); return send(box, { cmd: 'folder', tld, ip, path: p }, `New folder ${p}?`, on); });
  go('#fdel', () => {
    const p = path(), x = list.find((f) => f.path === p);
    if (!x) throw new Error(`There is no ${p} on this IP.`);
    if (x.file) return send(box, { cmd: 'fileDelete', tld, ip, path: p }, `Delete ${p}?`, on);
    const inside = list.filter((f) => f.path.startsWith(`${p}/`)).length;
    return send(box, { cmd: 'folderDelete', tld, ip, path: p }, `Delete the folder ${p}?`, [...on, ...(inside ? [['With everything in it', `${inside} folder(s) and file(s)`]] : []), ['Stays', 'the inscriptions themselves; only the entries go']]);
  });
  go('#fmove', () => {
    const p = path(), to = path('fnew'), x = list.find((f) => f.path === p);
    if (!x) throw new Error(`There is no ${p} on this IP.`);
    if (list.some((f) => f.path === to)) throw new Error(`${to} exists already.`);
    if (to === p || to.startsWith(`${p}/`)) throw new Error('A folder cannot go into itself.');
    return send(box, { cmd: 'move', tld, ip, path: p, dest: to }, `Move ${p}?`, [...on, ['To', to]]);
  });
  go('#ffile', () => {
    const p = path(), id = val(box, 'fid').toLowerCase();
    if (!/^[0-9a-f]{64}$/.test(id)) throw new Error('The inscription id is a txid (64 hex characters).');
    return send(box, { cmd: 'file', tld, ip, path: p, id }, `New file ${p}?`, [...on, ['Points at', id]]);
  });
}

// ---- Apps
async function apps(v, act, quiet) {
  const mine = await mb('mb_owner', [myAddr()]);
  const lists = await Promise.all((mine?.ips || []).map((x) => mb('mb_apps', [x.tld, x.ip]).catch(() => [])));
  const all = lists.flat();
  v.innerHTML = `<h2>Your apps on ${e(NETS[net()])}</h2>${all.length ? `<table class="tbl"><tr><th>Name</th><th>On</th><th>Version</th></tr>${all.map((a) => `<tr><td><b>${e(a.name)}</b></td><td class="mono">${xip(a, `${e(a.ip)}.${e(a.tld)}`)}</td><td>${e(a.version || '')}</td></tr>`).join('')}</table>` : '<p class="muted">No app yet.</p>'}
`;
  act.innerHTML = '<div class="box" id="mba1" data-keep="publish"></div>';
  if (!quiet) await X.uploadDraw(act.querySelector('#mba1'), net(), rateOf);   // beim Auffrischen zieht das Formular mit um
}

// ---- Protokoll
/** Wie lange die TLD-Preise noch gelten (rules.rs price, Nutzer 2026-12-25): bis einschliesslich Block `until`, danach ist jede
 *  TLD kostenlos. Ein Claim von jetzt steht fruehestens im naechsten Block. null = keine Aktivierung oder ein Knoten ohne Ablauf */
function term(st) {
  const a = st?.activation, now = Math.max(st?.tip ?? 0, st?.height ?? 0);
  if (!a?.until) return null;
  const left = a.until - now;   // so viele Bloecke mit Preis kommen noch
  return { until: a.until, left, over: left < 1, soon: left < (a.until - a.since) / 12 };
}
const blocksText = (n) => `${n.toLocaleString('en-US')} ${n === 1 ? 'block' : 'blocks'}`;
const untilText = (t) => (t.over ? `ended with block ${t.until}: a TLD costs only the network fee` : `hold until block ${t.until} (${blocksText(t.left)} left), then a TLD costs only the network fee`);

const renewed = new Map();   // Kette -> `since` der Preise, deren Erneuerung schon gesendet ist
/** Etwa die letzten 30 Tage und nach dem Ende der Preise: erneuern. Nur fuer den Protokoll-Besitzer, gesendet wird nur auf Klick */
export async function renewCard(el, named) {
  const n = X.chain();
  const st = NETS[n] ? await mb('mb_status') : null, a = st?.activation, t = term(st), me = NETS[n] ? myAddr() : null;
  const show = !!t && (t.soon || t.over) && (me ? me === a.owner : await named());
  if (X.chain() !== n) return;
  if (!show) { el.innerHTML = ''; return; }
  const sent = renewed.get(n) === a.since;
  el.innerHTML = `<div class="box" id="mbrn"><h2>TLD prices <span class="hx">${e(NETS[n])}</span></h2>
    <p>${t.over ? `They ended with block ${e(t.until)}. Every TLD costs only the network fee until you renew them.` : `They end with block ${e(t.until)}, in ${blocksText(t.left)}. After that every TLD costs only the network fee.`}</p>
    <p class="muted small">Only you see this card. Renewing sends the same prices and the same fee address again; they hold for another year from the block it is in. To change them: tab MoonBrix, Protocol.</p>
    ${sent ? '<p class="msg wait">Sent. The new year starts with its block.</p>' : btn('rngo', 'Renew')}</div>`;
  const box = el.querySelector('#mbrn');
  if (!sent) box.querySelector('#rngo').onclick = () => renew(box, n, a).then((r) => r && renewCard(el, named)).catch((err) => X.msg(box, err.message));
}
async function renew(box, n, a) {
  if (!await X.unlock(box)) return false;
  if (n !== 'kot') await X.loadParams();
  if (X.chain() !== n) return false;
  if (myAddr() !== a.owner) throw new Error(`Only the protocol owner can renew them: ${a.owner}`);
  await X.checkDust(n, a.fee, a.prices, unit());
  if (!await send(box, { cmd: 'setFees', fee: a.fee, prices: a.prices }, `Renew the TLD prices on ${NETS[n]}?`, [['Fee address', a.fee], ...X.priceLines(a.prices, unit()), ['They hold', 'one year from the block this is in']])) return false;
  renewed.set(n, a.since);
  return true;
}

async function proto(v, act) {
  const st = await mb('mb_status');
  const a = st?.activation, t = term(st);
  v.innerHTML = `<h2>MoonBrix on ${e(NETS[net()])}</h2>${a ? `<div class="kv"><span>Active since</span><span>block ${e(a.h)}</span><span>Protocol owner</span><span class="mono brk">${e(a.owner)}</span>
    <span>Fee address</span><span class="mono brk">${e(a.fee)}</span>${(a.prices || []).map(([l, p], i, arr) => `<span>${i + 1 < arr.length ? `${l}–${arr[i + 1][0] - 1} characters` : `from ${l} characters`}</span><span>${coin(p)} ${unit()}</span>`).join('')}
    ${t ? `<span>Prices</span><span>${e(untilText(t))}</span>` : ''}
    ${a.message ? `<span>Message</span><span>${e(a.message)}</span>` : ''}<span>Activation</span><span class="mono brk">${xa(`tx/${a.txid}`, e(a.txid))}</span></div>` : '<p class="muted">Not activated yet (see the top of the wallet).</p>'}
    <p class="muted small">${e(NETS[net()])}: up to ${e(st?.build?.opreturn_max)} bytes per OP_RETURN, ${e(st?.build?.opreturn_count)} per transaction${st?.build?.taproot ? ', larger commands in a Taproot envelope' : ''}. Height ${e(st?.height)}.</p>`;
  act.innerHTML = a && a.owner === myAddr() ? `<div class="box" id="mbp1"><h2>Change the fees</h2>${X.feeFields(a.fee, a.prices, unit())}${btn('feego', 'Set fees', 'alt')}${t ? '<p class="muted small">Every “Set fees” starts a new year, also with the same prices.</p>' : ''}</div>` : '<div class="box"><p class="muted">Only the protocol owner changes the fees.</p></div>';
  const b = act.querySelector('#mbp1');
  if (b) b.querySelector('#feego').onclick = async () => {
    try {
      const { fee, prices } = X.readFees(b);
      await X.checkDust(net(), fee, prices, unit());
      send(b, { cmd: 'setFees', fee, prices }, `Set the MoonBrix fees on ${NETS[net()]}?`, [['Fee address', fee], ...X.priceLines(prices, unit())]);
    } catch (err) { X.msg(b, err.message); }
  };
}
