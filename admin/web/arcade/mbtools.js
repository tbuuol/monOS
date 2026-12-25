// MoonBrix-Werkzeuge im Wallet (Nutzer 2026-12-19: "aehnlich den Omni- und Ord-Tools"). Seit 2026-12-20 auch auf
// Litecoin Testnet4 und Litecoin (Nutzer: fuer alle, die Kette folgt der Wallet-Kette): dort ist der Absender die
// Native-SegWit-Adresse des Kontos, gesendet ueber upload.js sendCmd (OP_RETURN oder Taproot-Umschlag).
// Mitte = Ansicht (Names, TLDs, Tokens, Files, Apps, Protocol), rechts = Aktionen des Reiters. Jede Aktion ist EIN
// MoonBrix-Befehl in einer Transaktion (Spec: ein Befehl je Transaktion), gesendet ueber mbSend aus app.js (bauen,
// pruefen, Gebuehr in zwei Durchlaeufen, Bestaetigung, signieren). Gesendet wird nur auf Klick.
//
// Einfacher Name (Nutzer 2026-12-19): Name eingeben -> auf der oeffentlichen TLD "lwq" die naechste freie IP
// ab 1.0.0.1 claimen (9), nach dem Block der IP den Namen geben (11). Grenze 1 IP je Adresse (MoonBrix-Vorgabe).

import * as U from './upload.js?v=14';
import * as T from './ordtx.js?v=2';

let X = null;
export function setup(ctx) { X = ctx; }

/** Die MoonBrix-Kette der Werkzeuge: die Wallet-Kette, wenn MoonBrix dort laeuft, sonst Kotia */
export const NETS = { kot: 'Kotia', ltctest: 'Litecoin Testnet4', ltc: 'Litecoin' };
const net = () => (NETS[X.chain()] ? X.chain() : 'kot');
const kot = () => net() === 'kot';
const cpOf = (n) => (X.chainParams()?.chains || []).find((c) => c.chain === n) || null;
const unit = () => (kot() ? X.HU : cpOf(net())?.unit || net());
const coin = (v) => (kot() ? X.pep(v) : `${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')}`);
function ready() {
  U.setup({ api: X.api, esc: X.esc, msg: X.msg, toast: X.toast, confirmCard: X.confirmCard, unlock: X.unlock, mbSend: X.mbSend, acct: X.acct, chainParams: X.chainParams });
}
/** Die eigene Adresse auf der Kette: Kotia = das Konto; sonst die SegWit-Adresse (nur entsperrt bekannt) oder null */
function myAddr() {
  if (kot()) return X.me().address;
  if (!X.acct() || !cpOf(net())) return null;
  ready();
  return U.senderOn(net());
}

export const PUBLIC_TLD = 'lwq';   // Nutzer 2026-12-19: die oeffentliche TLD von LiteWorlds ist .lwq
const SUBS = [['names', 'Names'], ['tlds', 'TLDs'], ['tok', 'Tokens'], ['files', 'Files'], ['apps', 'Apps'], ['proto', 'Protocol']];
const KINDS = [[0, 'fixed, indivisible'], [1, 'managed, indivisible'], [2, 'fixed, divisible'], [3, 'managed, divisible'], [4, 'NFT']];
let sub = 'names';
let selTld = PUBLIC_TLD;
let selIp = '';   // "tld ip" fuer Files

const e = (s) => X.esc(s);
const mb = (m, p = []) => X.mb(m, p, kot() ? undefined : net());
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

/** tLTC/LTC: einen Befehl ohne Toast senden (zweiter Schritt des Name-Claims) -> {txid} oder null */
async function sendRaw(box, c, opts) {
  await X.loadParams();
  ready();
  const txid = await U.sendCmd(net(), box, c, '', [], opts);
  return txid ? { txid } : null;
}

/** Einen Befehl senden; ok -> Toast + neu zeichnen */
async function send(box, c, what, lines, opts = {}) {
  try {
    let r;
    if (kot()) r = await X.mbSend(box, c, { what, lines, ...opts });
    else {
      if (!await X.unlock(box)) return null;
      await X.loadParams();
      ready();
      const txid = await U.sendCmd(net(), box, c, what, lines, { pay: opts.pay });
      r = txid ? { txid } : null;
    }
    if (r) { X.toast(`${what.replace(/\?$/, '')} – sent, counts with the next block.`); }
    return r;
  } catch (err) { X.msg(box, err.message); return null; }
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
export function claiming(on = net()) { return wait && wait.net === on && wait.addr === (on === 'kot' ? X.me()?.address : myAddr()) ? wait : null; }
export const claimText = (w) => `${fullName(w)} is on its way – yours with the next block (IP ${w.ip}).`;
function watchClaim(w) {
  clearTimeout(waitTimer);
  wait = w;
  waitTimer = setTimeout(() => claimTick(w).catch(() => {}).then(() => { if (wait === w) watchClaim(w); }), CLAIM_EVERY);
}
function claimEnd(text, kind) { clearTimeout(waitTimer); wait = null; X.toast(text, kind); X.named(); }
async function claimTick(w) {
  if (wait !== w) return;
  if (!X.me() || Date.now() - w.at > CLAIM_MOST) { clearTimeout(waitTimer); wait = null; if (X.me()) X.named(); return; }
  const ask = (x) => X.mb('mb_ip', [PUBLIC_TLD, x], w.net === 'kot' ? undefined : w.net);
  const v = await ask(w.ip);
  if (wait !== w || !v) return;
  if (v.owner !== w.addr) return claimEnd(`${w.ip}.${PUBLIC_TLD} went to someone else in the same block – please get your name again.`, 'err');
  if (v.name === w.name) return claimEnd(`${fullName(w)} is yours.`, 'ok');
  const other = await ask(w.name);
  if (wait === w && other && other.owner !== w.addr) claimEnd(`${fullName(w)} went to someone else. ${w.ip}.${PUBLIC_TLD} is yours: pick another name.`, 'err');
}

/** Name eingeben -> freie IP auf .lwq claimen und im selben Block benennen. `box` bekommt die Meldungen. */
export async function claimName(box, raw, onNet) {
  const was = X.chain;
  if (onNet !== undefined) X.chain = () => onNet;   // die Namen-Box links meint immer Kotia
  try { return await claimOn(box, raw); } finally { X.chain = was; }
}
async function claimOn(box, raw) {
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
    const r = await send(box, { cmd: 'ipClaim', tld: PUBLIC_TLD, ip }, `Get ${name}.${PUBLIC_TLD}?`,
      [['Transaction 1', `claim the free IP ${ip}.${PUBLIC_TLD}`], ['Transaction 2', `name it “${name}” – sent right after this one without asking again (about the same fee), both in the same block`]]);
    if (!r || !r.txid) return;
    const w = { net: net(), addr: me, name, ip, at: Date.now() };
    watchClaim(w);
    try {
      // auf tLTC/LTC genauso (Nutzer 2026-12-20): das Benennen gibt das Wechselgeld des Claims aus
      const r2 = kot() ? await X.mbSend(box, { cmd: 'ipName', tld: PUBLIC_TLD, ip, name }, { parent: r.txid, ask: false })
        : await sendRaw(box, { cmd: 'ipName', tld: PUBLIC_TLD, ip, name }, { parent: r.txid, ask: false });
      if (!r2) throw new Error('not sent');
      X.named();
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

// ------------------------------------------------------------------ Reiter
let shownIn = null;
/** Den offenen Reiter "Names" neu zeichnen (ein Claim ist unterwegs oder fertig) */
export function namesRefresh() { if (sub === 'names' && shownIn && shownIn[0].isConnected && !shownIn[0].classList.contains('hidden')) draw(...shownIn); }
export function draw(view, act) {
  shownIn = [view, act];
  if (!kot() && !myAddr()) {
    view.innerHTML = `<h2>MoonBrix on ${e(NETS[net()])}</h2><p class="muted">Unlock the page: your ${e(NETS[net()])} address comes from your keys.</p>`;
    act.innerHTML = '';
    return;
  }
  view.innerHTML = `<div class="chips" id="mbsub">${SUBS.map(([k, t]) => `<button type="button" data-s="${k}" class="${k === sub ? 'on' : ''}">${t}</button>`).join('')}</div><div id="mbview"><p class="muted">Loading …</p></div>`;
  view.querySelectorAll('[data-s]').forEach((b) => { b.onclick = () => { sub = b.dataset.s; draw(view, act); }; });
  const v = view.querySelector('#mbview');
  const fn = { names: names, tlds: tlds, tok: tokens, files: files, apps: apps, proto: proto }[sub];
  if (!kot()) X.loadParams().catch(() => {});
  fn(v, act).catch((err) => { v.innerHTML = `<p class="msg err">${e(err.message)}</p>`; });
}

// ---- Names
async function names(v, act) {
  const m = await mb('mb_owner', [myAddr()]) || {};
  const ips = m.ips || [], now = claiming();
  v.innerHTML = `<h2>Your names <span class="hx">${e(NETS[net()])}</span></h2>${m.shown ? `<p class="name">${e(m.shown)}</p><p class="muted small">Shown name: the IP you have held the longest.</p>` : '<p class="muted">No IP yet.</p>'}
    ${ips.length ? `<table class="tbl"><tr><th>Name</th><th>IP</th></tr>${ips.map((x) => `<tr><td><b>${e(x.name ? `${x.name}.${x.tld}` : '–')}</b></td><td class="mono">${e(x.ip)}.${e(x.tld)}</td></tr>`).join('')}</table>` : ''}`;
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
  act.querySelector('#nngo').onclick = () => claimOn(act.querySelector('#mbn1'), nn.value).catch((err) => X.msg(act.querySelector('#mbn1'), err.message));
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
    ${t ? `<div class="kv"><span>Owner</span><span class="mono brk">${e(t.owner)}${t.owner === me ? ' (you)' : ''}</span>
      <span>Who may claim</span><span>${t.mode === 0 ? 'only who is on the list (white list)' : 'everyone not on the list (black list)'}</span>
      <span>IPs per address</span><span>${e(t.limit)}${t.limit === 0 ? ' (closed for others)' : ''}</span>
      <span>List</span><span class="mono brk">${(t.list || []).map(e).join('<br>') || '(empty)'}</span>
      <span>IPs</span><span>${(t.ips || []).length}</span>${t.message ? `<span>Message</span><span>${e(t.message)}</span>` : ''}</div>
      ${(t.ips || []).length ? `<table class="tbl"><tr><th>IP</th><th>Name</th><th>Owner</th></tr>${t.ips.slice(0, 200).map((x) => `<tr><td class="mono">${e(x.ip)}</td><td>${e(x.name || '')}</td><td class="mono small">${e(x.owner)}</td></tr>`).join('')}</table>` : ''}` : ''}`;
  v.querySelectorAll('[data-t]').forEach((b) => { b.onclick = () => { selTld = b.dataset.t; tlds(v, act); }; });
  const prices = st?.activation?.prices || [];
  const priceOf = (s) => { const p = prices.filter((x) => x[0] <= s.length).sort((a, b) => b[0] - a[0])[0]; return p ? p[1] : null; };
  const mine = t && t.owner === me;
  act.innerHTML = `<div class="box" id="mbt1"><h2>Claim a TLD</h2>${field('tn', 'TLD', `placeholder="e.g. ${PUBLIC_TLD}"`)}
      <label for="tm">Who may claim IPs in it</label><select id="tm"><option value="1">everyone not on the list (black list)</option><option value="0">only who is on the list (white list)</option></select>
      ${field('tmsg', 'Message (optional, stays forever)')}<p class="msg muted small" id="tnm"></p>${btn('tngo', 'Claim the TLD')}
      <p class="muted small">After the claim: 1 IP per address (change below). You yourself may claim any number of IPs in your TLD.</p></div>
    ${mine ? `<div class="box" id="mbt2"><h2>Manage .${e(selTld)}</h2>
      <label for="tmm">Who may claim</label><select id="tmm"><option value="1" ${t.mode === 1 ? 'selected' : ''}>black list</option><option value="0" ${t.mode === 0 ? 'selected' : ''}>white list</option></select>${btn('tmmgo', 'Set', 'alt')}
      ${field('tl', 'IPs per address (0 = nobody else)', `type="number" min="0" value="${e(t.limit)}"`)}${btn('tlgo', 'Set the limit', 'alt')}
      ${field('tla', 'Address (or name.tld) for the list')}<div class="row"><button type="button" class="alt" id="tlaadd">Add to list</button><button type="button" class="alt" id="tladel">Remove from list</button><button type="button" class="alt" id="tlaclr">Clear list</button></div>
      ${field('tgv', 'Give the TLD to (name.tld or address)')}${btn('tgvgo', 'Give the TLD', 'alt')}</div>` : ''}`;
  const b1 = act.querySelector('#mbt1'), tn = act.querySelector('#tn'), tnm = act.querySelector('#tnm');
  tn.oninput = async () => {
    const s = tn.value.trim().toLowerCase();
    if (!s) { tnm.textContent = ''; return; }
    if (!okTld(s)) { tnm.className = 'msg err small'; tnm.textContent = '1–32 of a–z, 0–9, - (not at the start or end)'; return; }
    const p = priceOf(s), taken = all.some((x) => x.tld === s);
    tnm.className = `msg ${taken || p == null ? 'err' : 'ok'} small`;
    tnm.textContent = taken ? `.${s} is taken` : p == null ? 'no price for this length' : (p > 0 ? `.${s} is free ✓ – ${coin(p)} ${unit()} to the MoonBrix fee address` : `.${s} is free ✓ – no price`);
  };
  act.querySelector('#tngo').onclick = async () => {
    const s = val(b1, 'tn').toLowerCase(), p = priceOf(s);
    if (!okTld(s)) return X.msg(b1, 'Not a TLD name.');
    if (!st?.activation || p == null) return X.msg(b1, 'MoonBrix is not active, or there is no price for this length.');
    // Preis 0: keine Zahlung (ein Ausgang mit 0 Coins waere Dust); Preis zwischen 0 und der Staubgrenze der
    // Gebuehren-Adresse: auf die Grenze anheben, die Regel verlangt nur "mindestens der Preis" (Nutzer 2026-12-20)
    const fa = st.activation.fee;
    let pay = p;
    if (p > 0) {
      try { pay = Math.max(p, await X.dustFor(net(), fa)); } catch (err) { return X.msg(b1, err.message); }
    }
    send(b1, { cmd: 'tldClaim', tld: s, mode: Number(val(b1, 'tm')), message: val(b1, 'tmsg') }, `Claim .${s}?`,
      [['TLD', `.${s}`], ['Price', p > 0 ? `${coin(p)} ${unit()} → ${fa}` : 'free'], ...(pay > p ? [['Paid', `${coin(pay)} ${unit()} (dust limit of the fee address)`]] : [])],
      { pay: p > 0 ? [{ to: fa, value: pay }] : [] });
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

// ---- Tokens
async function tokens(v, act) {
  const me = myAddr();
  const [bal, mine] = await Promise.all([mb('mb_balances', [me]), mb('mb_owner', [me])]);
  const props = await Promise.all((bal || []).map((b) => mb('mb_property', [b.ticker]).catch(() => null)));
  v.innerHTML = `<h2>Tokens</h2>${(bal || []).length ? `<table class="tbl"><tr><th>Ticker</th><th>Name</th><th>Balance</th><th>Kind</th></tr>${bal.map((b, i) => `<tr><td><b>${e(b.ticker)}</b></td><td>${e(props[i]?.name || '')}</td><td>${e(b.balance)}</td><td class="small">${e(KINDS.find((k) => k[0] === props[i]?.kind)?.[1] || '')}</td></tr>`).join('')}</table>` : '<p class="muted">No tokens on this address.</p>'}
    <p class="muted small">Amounts are whole units as MoonBrix counts them. A property belongs to an IP: whoever holds the IP manages it.</p>`;
  const own = (mine?.ips || []).map((x) => `<option value="${e(x.tld)} ${e(x.ip)}">${e(x.name ? `${x.name}.${x.tld}` : `${x.ip}.${x.tld}`)}</option>`).join('');
  act.innerHTML = `<div class="box" id="mbk1"><h2>Send tokens</h2>${field('kt', 'Ticker', 'placeholder="e.g. MBX"')}${field('ka', 'Amount', 'type="number" min="1"')}${field('kto', 'To (name.tld or address)')}${btn('kgo', 'Send')}</div>
    <div class="box" id="mbk2"><h2>Create a property</h2>${own ? `<label for="ci">On your IP</label><select id="ci">${own}</select>
      <label for="ck">Kind</label><select id="ck">${KINDS.map(([k, t]) => `<option value="${k}">${e(t)}</option>`).join('')}</select>
      ${field('cn', 'Name')}${field('ct', 'Ticker (3–5 capitals)', 'maxlength="5"')}${field('cs', 'Amount (fixed kinds only)', 'type="number" min="1"')}${btn('cgo', 'Create', 'alt')}` : '<p class="muted">You need an IP first (tab Names).</p>'}</div>
    <div class="box" id="mbk3"><h2>Mint</h2><p class="muted small">Managed properties: the holder of the property's IP mints.</p>${field('mt', 'Ticker')}${field('ma', 'Amount', 'type="number" min="1"')}${btn('mgo', 'Mint', 'alt')}</div>`;
  const amt = (box, id) => { const n = Number(val(box, id)); if (!Number.isSafeInteger(n) || n < 1) throw new Error('The amount is a whole number from 1.'); return n; };
  act.querySelector('#kgo').onclick = async () => {
    const box = act.querySelector('#mbk1');
    try {
      const ticker = val(box, 'kt').toUpperCase(), amount = amt(box, 'ka'), to = await target(val(box, 'kto'));
      send(box, { cmd: 'tokenSend', ticker, amount, to: await toScript(to) }, `Send ${amount} ${ticker}?`, [['To', to]]);
    } catch (err) { X.msg(box, err.message); }
  };
  if (own) act.querySelector('#cgo').onclick = () => {
    const box = act.querySelector('#mbk2');
    try {
      const [tld, ip] = val(box, 'ci').split(' '), kind = Number(val(box, 'ck')), name = val(box, 'cn'), ticker = val(box, 'ct').toUpperCase();
      if (!/^[A-Z]{3,5}$/.test(ticker)) throw new Error('The ticker has 3–5 capital letters.');
      if (!name) throw new Error('The property needs a name.');
      const fixed = kind === 0 || kind === 2;
      const c = { cmd: 'propCreate', tld, ip, kind, name, ticker, ...(fixed ? { supply: amt(box, 'cs') } : {}) };
      send(box, c, `Create ${ticker}?`, [['On', `${ip}.${tld}`], ['Kind', KINDS[kind][1]], ['Name', name], ...(fixed ? [['Amount', String(c.supply)]] : [])]);
    } catch (err) { X.msg(box, err.message); }
  };
  act.querySelector('#mgo').onclick = () => {
    const box = act.querySelector('#mbk3');
    try { const ticker = val(box, 'mt').toUpperCase(), amount = amt(box, 'ma'); send(box, { cmd: 'mint', ticker, amount }, `Mint ${amount} ${ticker}?`, [['Ticker', ticker]]); } catch (err) { X.msg(box, err.message); }
  };
}

// ---- Files
async function files(v, act) {
  const mine = await mb('mb_owner', [myAddr()]);
  const ips = mine?.ips || [];
  if (!ips.length) { v.innerHTML = '<h2>Files</h2><p class="muted">Files live on an IP: get one first (tab Names).</p>'; act.innerHTML = ''; return; }
  if (!ips.some((x) => `${x.tld} ${x.ip}` === selIp)) selIp = `${ips[0].tld} ${ips[0].ip}`;
  const [tld, ip] = selIp.split(' ');
  const list = await mb('mb_files', [tld, ip]);
  v.innerHTML = `<h2>Files</h2><label for="fip">IP</label><select id="fip">${ips.map((x) => `<option value="${e(x.tld)} ${e(x.ip)}" ${`${x.tld} ${x.ip}` === selIp ? 'selected' : ''}>${e(x.name ? `${x.name}.${x.tld}` : `${x.ip}.${x.tld}`)}</option>`).join('')}</select>
    ${(list || []).length ? `<table class="tbl"><tr><th>Path</th><th>Points at</th></tr>${list.map((f) => `<tr><td class="mono">${e(f.path)}${f.file ? "" : "/"}</td><td class="mono small">${e(f.file ? `${String(f.file).slice(0, 16)}…` : "folder")}</td></tr>`).join('')}</table>` : '<p class="muted">No folders or files on this IP.</p>'}`;
  v.querySelector('#fip').onchange = (ev) => { selIp = ev.target.value; files(v, act); };
  act.innerHTML = `<div class="box" id="mbf1"><h2>Inscribe a file</h2><p class="muted small">One transaction: up to about 89,000 bytes for now. The id is the txid.</p>
      <input id="ff" type="file">${btn('ffgo', 'Inscribe')}<p class="msg muted small mono brk" id="ffid"></p></div>
    <div class="box" id="mbf2"><h2>On ${e(`${ip}.${tld}`)}</h2>${field('fp', 'Path, e.g. games/run')}
      <div class="row"><button type="button" class="alt" id="fdir">New folder</button><button type="button" class="alt" id="fdel">Delete file</button></div>
      ${field('fid', 'Inscription id (for a file)')}${btn('ffile', 'New file at the path', 'alt')}</div>`;
  act.querySelector('#ffgo').onclick = async () => {
    const box = act.querySelector('#mbf1'), f = box.querySelector('#ff').files[0];
    if (!f) return X.msg(box, 'Pick a file.');
    const data = new Uint8Array(await f.arrayBuffer());
    if (data.length > 89800) return X.msg(box, `${data.length.toLocaleString('en-GB')} bytes – too big for one transaction for now.`);
    const r = await send(box, { cmd: 'inscribe', mime: f.type || 'application/octet-stream', name: f.name, data }, `Inscribe ${f.name}?`, [['File', `${f.name}, ${data.length.toLocaleString('en-GB')} bytes`]]);
    if (r?.txid) { box.querySelector('#ffid').textContent = `id: ${r.txid}`; act.querySelector('#fid').value = r.txid; }
  };
  const b2 = act.querySelector('#mbf2');
  const path = () => { const p = val(b2, 'fp').replace(/^\/+|\/+$/g, ''); if (!p) throw new Error('Write a path.'); return p; };
  act.querySelector('#fdir').onclick = () => { try { const p = path(); send(b2, { cmd: 'folder', tld, ip, path: p }, `New folder ${p}?`, [['On', `${ip}.${tld}`]]); } catch (err) { X.msg(b2, err.message); } };
  act.querySelector('#fdel').onclick = () => { try { const p = path(); send(b2, { cmd: 'fileDelete', tld, ip, path: p }, `Delete ${p}?`, [['On', `${ip}.${tld}`]]); } catch (err) { X.msg(b2, err.message); } };
  act.querySelector('#ffile').onclick = () => {
    try {
      const p = path(), id = val(b2, 'fid').toLowerCase();
      if (!/^[0-9a-f]{64}$/.test(id)) throw new Error('The inscription id is a txid (64 hex characters).');
      send(b2, { cmd: 'file', tld, ip, path: p, id }, `New file ${p}?`, [['On', `${ip}.${tld}`], ['Points at', id]]);
    } catch (err) { X.msg(b2, err.message); }
  };
}

// ---- Apps
async function apps(v, act) {
  const mine = await mb('mb_owner', [myAddr()]);
  const lists = await Promise.all((mine?.ips || []).map((x) => mb('mb_apps', [x.tld, x.ip]).catch(() => [])));
  const all = lists.flat();
  v.innerHTML = `<h2>Your apps on ${e(NETS[net()])}</h2>${all.length ? `<table class="tbl"><tr><th>Name</th><th>On</th><th>Version</th></tr>${all.map((a) => `<tr><td><b>${e(a.name)}</b></td><td class="mono">${e(a.ip)}.${e(a.tld)}</td><td>${e(a.version || '')}</td></tr>`).join('')}</table>` : '<p class="muted">No app yet.</p>'}
`;
  act.innerHTML = '<div class="box" id="mba1"></div>';
  X.uploadDraw(act.querySelector('#mba1'), net());
}

// ---- Protokoll
async function proto(v, act) {
  const st = await mb('mb_status');
  const a = st?.activation;
  v.innerHTML = `<h2>MoonBrix on ${e(NETS[net()])}</h2>${a ? `<div class="kv"><span>Active since</span><span>block ${e(a.h)}</span><span>Protocol owner</span><span class="mono brk">${e(a.owner)}</span>
    <span>Fee address</span><span class="mono brk">${e(a.fee)}</span>${(a.prices || []).map(([l, p], i, arr) => `<span>${i + 1 < arr.length ? `${l}–${arr[i + 1][0] - 1} characters` : `from ${l} characters`}</span><span>${coin(p)} ${unit()}</span>`).join('')}
    ${a.message ? `<span>Message</span><span>${e(a.message)}</span>` : ''}<span>Activation</span><span class="mono brk">${e(a.txid)}</span></div>` : '<p class="muted">Not activated yet (see the top of the wallet).</p>'}
    <p class="muted small">${e(NETS[net()])}: up to ${e(st?.build?.opreturn_max)} bytes per OP_RETURN, ${e(st?.build?.opreturn_count)} per transaction${st?.build?.taproot ? ', larger commands in a Taproot envelope' : ''}. Height ${e(st?.height)}.</p>`;
  act.innerHTML = a && a.owner === myAddr() ? `<div class="box" id="mbp1"><h2>Change the fees</h2>${X.feeFields(a.fee, a.prices, unit())}${btn('feego', 'Set fees', 'alt')}</div>` : '<div class="box"><p class="muted">Only the protocol owner changes the fees.</p></div>';
  const b = act.querySelector('#mbp1');
  if (b) b.querySelector('#feego').onclick = async () => {
    try {
      const { fee, prices } = X.readFees();
      await X.checkDust(net(), fee, prices, unit());
      send(b, { cmd: 'setFees', fee, prices }, `Set the MoonBrix fees on ${NETS[net()]}?`, [['Fee address', fee], ...X.priceLines(prices, unit())]);
    } catch (err) { X.msg(b, err.message); }
  };
}
