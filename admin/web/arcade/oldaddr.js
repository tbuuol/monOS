// Coins von den alten Arcade-Adressen umziehen (Nutzer 2026-12-25, Plan /state/log/alte-adressen-plan-2026-12-25.md).
// Die Legacy-Arcade und arcade-v1 leiteten zu Beginn jedes Mainnet ausser Bitcoin ueber Dogecoins Coin-Type 3 ab, diese
// Wallet nimmt die registrierten (wallet.js SLIP44). Nach dem Entsperren rechnet die Seite die alten Adressen aus und fragt
// die Box, was dort liegt (/api/old/find). Nur wenn etwas da ist, erscheint der Kasten auf der Kette. Umgezogen wird nur auf
// Klick, Schritt fuer Schritt: die Box baut, die Seite prueft und signiert. Gespeichert wird nichts, Schluessel bleiben hier.
//   Reihenfolge (LTC): Omni-NFTs, Omni-Guthaben (brauchen einen Coin der alten Adresse), freie LTC-20 (als Transfer
//   eingeschrieben), dann die Coins: mit Runen einzeln, mit Inschrift 1:1, das Geld zuletzt.
import * as W from './wallet.js?v=19';
import * as T from './ordtx.js?v=5';
import * as D from './ordsign.js?v=3';
import * as K from './kit.js?v=6';

/** Dogecoins Coin-Type, mit dem frueher alles abgeleitet wurde, und die Plaetze /0/i, die v1 benutzte */
export const OLD = 3;
export const SLOTS = 8;
let X = null;   // Helfer aus app.js (api, esc, pep, msg, toast, note, confirmCard, unlock, acct, chain, chainParams, show, setBusy, txLink, changed)
export function setup(x) {
  if (!X) x.note.register('old', { html: (i) => `<span class="nf-txt">${x.esc(i.text)}</span><div class="nf-acts"><button type="button" data-act="show">Show</button></div>`, act: (i) => X.show(i.data?.chain) });
  X = x;
}
const e = (s) => X.esc(s);

/** Ketten, deren Adressen heute anders sind als frueher */
export const affected = (c) => !c.testnet && c.chain !== 'btc' && W.coinType(c) !== OLD;
const known = (c) => W.typesOf(c).filter((t) => t !== 'pq');   // Quantum Q gibt es hier erst seit 2026-12-29: von frueher liegt dort nichts
const typesOf = (c) => [...known(c), ...(known(c).length > 1 ? ['taproot'] : [])];
const cpOf = (chain) => (X.chainParams()?.chains || []).find((c) => c.chain === chain);

// ------------------------------------------------------------------ Finden
let S = { acct: null, keys: {}, data: {}, fees: {}, told: new Set(), busy: false, timer: null };   // fees: Kette -> selbst eingetragene Gebuehr; told: schon gemeldete Ketten
/** Nach Sperren, Abmelden oder Kontowechsel ist alles Alte vergessen */
function fresh() {
  const a = X.acct();
  if (S.acct !== a) { clearTimeout(S.timer); S = { acct: a, keys: {}, data: {}, fees: {}, told: new Set(), busy: false, timer: null, asked: false }; }
  return !!a;
}

/** Die alten Schluessel einer Kette: {Adresse: {key, type, path, script}} */
export function oldKeys(a, c) {
  const out = {};
  for (const k of W.keysAt(a, c, OLD, SLOTS, typesOf(c))) out[k.address] = { key: k.key, type: k.type, path: k.path, script: T.scriptOf(c, k.address) };
  return out;
}

/** Einmal je Anmeldung alle Ketten fragen (`chains`: nur diese, nach einem Schritt) */
export async function look(chains = null) {
  if (!fresh() || (!chains && S.asked) || !X.chainParams()) return;
  const mine = S;
  if (!chains) S.asked = true;
  const ask = {};
  for (const c of X.chainParams().chains.filter(affected)) {
    if (chains && !chains.includes(c.chain)) continue;
    if (!S.keys[c.chain]) {
      await new Promise((r) => setTimeout(r, 0));   // das Ableiten blockiert die Seite nur in kleinen Stuecken
      if (mine !== S || X.acct() !== mine.acct) return;
      S.keys[c.chain] = oldKeys(S.acct, c);
    }
    ask[c.chain] = Object.keys(S.keys[c.chain]);
  }
  if (!Object.keys(ask).length) return;
  let r;
  try { r = await X.api('/api/old/find', { chains: ask }); } catch { if (mine === S && !chains) S.asked = false; return; }
  if (mine !== S) return;
  Object.assign(S.data, r.chains || {});
  draw(); tell();
}
/** Jede Kette, auf der noch etwas liegt, steht oben in den Meldungen, bis dort nichts mehr ist (B20). Wer sie wegklickt, sieht sie
 *  bei der naechsten Anmeldung wieder */
function tell() {
  for (const [chain, d] of Object.entries(S.data)) {
    const id = `old ${chain}`, { out, wait } = steps(d);
    if (d.error) continue;
    if (!out.length && !wait.length) { X.note.remove(id); continue; }
    const tokens = (d.omni || []).some((a) => a.tokens.some((t) => positive(t.balance))) || (d.ltc20 || []).some((t) => positive(t.total));
    const what = [d.plain?.coins ? `${X.pep(d.plain.sats)} ${d.unit}` : '', d.inscribed?.coins ? count(d.inscribed.coins, 'inscription') : '', d.runes?.coins ? 'runes' : '', tokens ? 'tokens' : ''].filter(Boolean).join(', ');
    const text = `Old addresses on ${cpOf(chain)?.name || chain}: ${what ? `${what} can be moved` : 'the rest waits for the next block'}`;
    if (X.note.get(id)) X.note.update(id, { text }); else if (!S.told.has(chain)) X.note.add({ id, kind: 'info', type: 'old', text, data: { chain } });
    S.told.add(chain);
  }
}

const positive = (s) => /[1-9]/.test(String(s ?? ''));
/** Was als Naechstes umziehen kann: [{kind, ...}], und worauf gewartet wird */
export function steps(d) {
  const out = [], wait = [];
  if (!d || d.error) return { out, wait };
  const money = new Set(d.plain_at || []), young = new Set(d.waiting_at || []);
  for (const a of d.omni || []) {
    const can = a.tokens.filter((t) => positive(t.balance) && !positive(t.frozen));
    if (!can.length) continue;
    if (a.pending) { wait.push('Omni tokens'); continue; }
    if (!money.has(a.address)) { if (young.has(a.address)) wait.push('Omni tokens'); else out.push({ kind: 'nocoin', at: a }); continue; }
    const nft = can.flatMap((t) => (t.nft || []).map((r) => ({ id: t.propertyid, name: t.name, from: r.tokenstart, to: r.tokenend })));
    if (nft.length) { out.push({ kind: 'nft', at: a, ...nft[0], left: nft.length }); continue; }
    const eco = [1, 2].filter((n) => can.some((t) => (testEco(t.propertyid) ? 2 : 1) === n));
    // omni_funded_sendall gibt alles Geld der alten Adresse mit: nur beim letzten Oekosystem
    out.push({ kind: 'omni', at: a, eco: eco[0], last: eco.length === 1, tokens: can.filter((t) => (testEco(t.propertyid) ? 2 : 1) === eco[0]) });
  }
  for (const t of d.ltc20 || []) {
    if (!positive(t.available)) {
      // der Coin mit der Transfer-Inschrift ist schon unterwegs: gezaehlt wird der Umzug erst mit dem Block
      if (positive(t.total) && !d.inscribed?.coins) wait.push(`${t.tick} (${d.token_name})`);
      continue;
    }
    if (young.has(t.address)) wait.push(`${t.tick} (${d.token_name})`); else out.push({ kind: 'tick', t });
  }
  const holds = new Set((d.omni || []).filter((a) => a.tokens.some((t) => positive(t.balance) && !positive(t.frozen))).map((a) => a.address));
  if (d.inscribed?.coins || d.runes?.coins || [...money].some((a) => !holds.has(a))) out.push({ kind: 'coins' });
  if (d.waiting?.coins) wait.push(`${d.waiting.coins} coin${d.waiting.coins === 1 ? '' : 's'}`);
  if (d.unchecked?.coins) wait.push(`${d.unchecked.coins} coin${d.unchecked.coins === 1 ? '' : 's'} not checked for inscriptions yet`);
  return { out, wait };
}
const testEco = (id) => Number(id) === 2 || Number(id) >= 2147483651;
/** 18 Stellen -> "12.5" */
export function dec18(v) { const n = BigInt(v), f = String(n % 10n ** 18n).padStart(18, '0').replace(/0+$/, ''); return `${n / 10n ** 18n}${f ? `.${f}` : ''}`; }

// ------------------------------------------------------------------ Anzeigen
const count = (n, one) => `${n} ${one}${n === 1 ? '' : 's'}`;
export function anything(d) {
  return !!d && !d.error && !!(d.plain?.coins || d.inscribed?.coins || d.runes?.coins || d.unchecked?.coins || d.waiting?.coins || (d.moonbrix || []).length
    || (d.omni || []).some((a) => a.tokens.some((t) => positive(t.balance) || positive(t.reserved) || positive(t.frozen))) || (d.ltc20 || []).some((t) => positive(t.total) || positive(t.available)));
}
export function draw() {
  const el = document.querySelector('#oldbox');
  if (!el || S.busy) return;
  if (X.off()) { el._html = ''; el.innerHTML = ''; return; }   // die alten Coins ziehen zu Account 1 um: nur dort zeigen
  const chain = X.chain(), c = cpOf(chain), d = fresh() ? S.data[chain] : null;
  if (!c || !anything(d)) { el._html = ''; el.innerHTML = ''; return; }
  const u = d.unit, row = (k, v) => `<b>${e(k)}</b><span>${v}</span>`;
  const money = (x) => `${e(X.pep(x.sats))} ${e(u)} (${count(x.coins, 'coin')})`;
  const rows = [];
  if (d.plain.coins) rows.push(row(d.borrowed ? 'Coins' : 'Free coins', money(d.plain)));
  if (d.inscribed?.coins) rows.push(row('Inscriptions', `on ${count(d.inscribed.coins, 'coin')}${list(d, (x) => x.count && !x.runes.length, (x) => `${x.inscriptions[0].slice(0, 10)}…${x.count > 1 ? ` +${x.count - 1}` : ''}`)}`));
  if (d.runes?.coins) rows.push(row('Runes', `on ${count(d.runes.coins, 'coin')}${list(d, (x) => x.runes.length, (x) => x.runes.join(', '))}`));
  for (const a of d.omni || []) for (const t of a.tokens) if (positive(t.balance) || positive(t.reserved) || positive(t.frozen)) rows.push(row('Omni', `${e(t.balance)} ${e(t.name)} (#${e(t.propertyid)})${positive(t.frozen) ? ' – frozen, stays' : positive(t.reserved) ? ` · ${e(t.reserved)} reserved, stays` : ''}`));
  for (const t of d.ltc20 || []) if (positive(t.total) || positive(t.available)) rows.push(row(d.token_name, `${e(dec18(t.available || 0))} ${e(t.tick)}${BigInt(t.total || 0) > BigInt(t.available || 0) ? ` · ${e(dec18(BigInt(t.total) - BigInt(t.available || 0)))} in transfer inscriptions, move with their coins` : ''}`));
  for (const m of d.moonbrix || []) rows.push(row('MoonBrix', `${e(m.shown || '')}${m.ips ? ` · ${count(m.ips, 'IP')}` : ''}${(m.tlds || []).length ? ` · ${m.tlds.map((t) => `.${e(t)}`).join(' ')}` : ''} – stays on the old address`));
  const { out, wait } = steps(d), next = out.find((x) => x.kind !== 'nocoin');
  const notes = [];
  if (out.some((x) => x.kind === 'nocoin')) notes.push(`The Omni tokens on ${e(out.find((x) => x.kind === 'nocoin').at.address)} need a free coin on that old address to be moved: send a little ${e(u)} there first.`);
  if (d.omni_unread || d.ltc20_unread) notes.push('Not all token balances could be read right now.');
  if (d.borrowed) notes.push('Inscriptions are not recognized on borrowed chains. So every coin is moved whole and on its own – whatever sits on it stays on it. Token balances (PRC-20 and the like) hang on the address and are not seen here.');
  if ((d.omni || []).length) notes.push('Issuer rights of Omni properties stay with the old address.');
  if (wait.length) notes.push(`Waiting for the next block: ${e([...new Set(wait)].join(', '))}.`);
  const html = `<div class="box" id="oldin"><h2>Old addresses</h2>
    <p class="muted small">The first Arcade versions derived this chain's addresses with Dogecoin's path. This is still there, and it belongs to your words:</p>
    <div class="kv">${rows.join('')}</div>
    ${next ? `<div id="oldfeel"></div>
    <div class="row"><button type="button" id="oldgo">${e(label(next))}</button></div>` : ''}
    ${notes.map((n) => `<p class="muted small">${n}</p>`).join('')}<div id="oldres"></div></div>`;
  if (el._html === `${chain} ${html}`) return;   // nichts Neues: was dort eingetragen ist, bleibt stehen
  el._html = `${chain} ${html}`; el.innerHTML = html;
  if (!next) return;
  const q = (s) => el.querySelector(s), mine = S;
  const fee = K.feeLine(q('#oldfeel'), { id: 'oldfee', chain, value: S.fees[chain] || '', changed: (own) => { mine.fees[chain] = own; } });
  q('#oldgo').onclick = () => go(q('#oldin'), chain, c, d, next, fee);
}
const list = (d, want, text) => { const l = (d.contents || []).filter(want).slice(0, 6).map(text); return l.length ? `: <span class="mono brk">${e(l.join(' · '))}</span>` : ''; };
const label = (s) => ({ nft: `Move Omni NFT${s.from === s.to ? '' : 's'} …`, omni: 'Move Omni tokens …', tick: `Move ${s.t?.tick} …`, coins: 'Move to your new address …' }[s.kind]);

// ------------------------------------------------------------------ Pruefen und Signieren
/** Gebuehr fuer die gemessene Groesse; die Dogecoin-Familie rechnet je angefangenes Kilobyte (v1 fee_for_size) */
export function feeFor(vsize, rate, perKb) { return perKb ? Math.ceil((Math.floor(vsize / 1000) + 1) * 1000 * rate) : Math.ceil(vsize * rate) + 1; }

/** Prueft den Umzug der Box gegen die eigenen Schluessel und signiert. `d`: die Antwort von /api/old/find (was auf welchem
 *  Coin liegt), `old`/`own`: {Adresse: {key, type, script}}, `dest`: Skript der neuen Adresse, selbst gerechnet. */
export function checkMove(o, d, old, own, dest) {
  const tx = o.tx, no = (why) => { throw new Error(`${why} – nothing signed.`); };
  if (!tx.inputs.length || !tx.outputs.length) no('The box offered an empty transaction');
  const keys = { ...old, ...own }, held = new Map(d.held || []), seen = new Set();
  const isOld = tx.inputs.map((i) => {
    const k = keys[i.address], id = `${i.txid}:${i.vout}`;
    if (!k || k.script !== i.script || k.type !== i.kind) no('The box offered coins that are not yours');
    if (seen.has(id)) no('The box offered a coin twice');
    seen.add(id);
    return i.address in old;
  });
  if (tx.outputs.some((x) => x.script !== dest || !(x.value > 0))) no('An output does not go to your new address');
  const lastOld = isOld.lastIndexOf(true);
  if (lastOld < 0) no('Nothing would be moved');
  if (isOld.slice(0, lastOld).includes(false)) no('Your own coins stand before the old ones');
  const whole = (n) => tx.outputs[n]?.value === tx.inputs[n].amount;
  const fee = tx.inputs.reduce((a, i) => a + i.amount, 0) - tx.outputs.reduce((a, x) => a + x.value, 0);
  if (fee !== tx.fee || !(fee > 0)) no('The fee does not add up');
  if (d.borrowed) {
    // jeder alte Coin ganz auf den Ausgang gleicher Nummer; nur der allerletzte Eingang darf die Gebuehr tragen
    for (let n = 0; n <= lastOld; n++) if (!whole(n) && !(n === tx.inputs.length - 1 && tx.outputs[n]?.value === tx.inputs[n].amount - fee)) no('A coin would not arrive whole');
  } else {
    tx.inputs.forEach((i, n) => {
      const why = held.get(`${i.txid}:${i.vout}`) || '';
      if (!why) return;
      if (!isOld[n]) no('One of your own inscriptions would be spent');
      if (why.includes('runes') && (n !== 0 || tx.inputs.slice(1).some((x) => held.has(`${x.txid}:${x.vout}`)))) no('Runes would get mixed');
      // vor diesem Coin geht alles 1:1, er selbst ganz (oder allein, aufgefuellt bis zur Staubgrenze)
      for (let k = 0; k < n; k++) if (!whole(k)) no('An inscription would end up on another coin');
      if (!whole(n) && !(n === 0 && tx.outputs[0].value > i.amount)) no('An inscription would not arrive whole');
    });
  }
  return { ...W.signInputs(tx, keys), fee, moved: tx.inputs.reduce((a, i, n) => a + (isOld[n] ? i.amount : 0), 0), helped: isOld.includes(false) };
}

/** Prueft einen Omni-Umzug: Absender die alte Adresse, Empfaenger die neue, sonst nur eigene Ausgaenge und die Nutzlast */
export function checkOmni(o, from, to, keys) {
  const no = (why) => { throw new Error(`${why} – nothing signed.`); }, d = o.decoded || {}, mine = new Set(Object.values(keys).map((k) => k.script));
  if (o.from !== from || d.sendingaddress !== from) no('The box offered another sender');
  if (d.valid !== true) no(`Omni would not accept it${d.invalidreason ? ` (${d.invalidreason})` : ''}`);
  if (d.referenceaddress !== to) no('The tokens would go to another address');
  if (!o.tx.inputs.every((i) => keys[i.address]?.script === i.script)) no('The box offered coins that are not yours');
  if (o.tx.outputs.some((x) => !mine.has(x.script) && !(x.value === 0 && x.script.startsWith('6a')))) no('An output does not go to you');
  return W.signInputs(o.tx, keys);
}

/** Die heutigen Adressen des Kontos auf der Kette */
function ownKeys(a, c) {
  const out = {}, by = {};
  for (const type of known(c)) {
    const key = W.keyFor(a, c, type), address = W.addressOf(c, type, key);
    out[address] = { key, type, script: T.scriptOf(c, address) };
    by[type] = address;
  }
  return { keys: out, by, to: by.native || by.legacy };
}

// ------------------------------------------------------------------ Ein Schritt
async function go(box, chain, c, d, s, field) {
  const btn = box.querySelector('#oldgo');
  let fee;
  try { fee = { rate: field.rate(), level: field.level() }; } catch (err) { field.open(); return X.msg(box, err.message); }
  if (!await X.unlock(box)) return;
  if (!fresh() || !S.keys[chain]) return;
  S.busy = true; X.setBusy(true); btn.disabled = true;
  const mine = S;
  let sent = null;
  try {
    X.msg(box, 'The box builds the transaction …', 'wait');
    // frisch nachsehen: seit dem Entsperren kann etwas dazugekommen oder umgezogen sein
    await look([chain]);
    d = S.data[chain];
    const now = steps(d).out.find((x) => x.kind !== 'nocoin');
    if (mine !== S || !now || label(now) !== label(s)) { again(chain, 1500); throw new Error('Something changed on the old addresses – please look again.'); }
    s = now;
    const ctx = { box, chain, c, d, s, fee, old: S.keys[chain], own: ownKeys(S.acct, c), acct: S.acct, fmt: (v) => `${X.pep(v)} ${d.unit}` };
    for (sent = 'again'; sent === 'again';) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
      sent = await ({ coins: moveCoins, omni: moveOmni, nft: moveOmni, tick: moveTick }[s.kind])(ctx);
      if (sent === 'again') K.put(field.input, String(fee.rate));
    }
    if (!sent) return X.msg(box, 'Cancelled. Nothing was sent.', 'muted');
    X.toast(`Sent. ${K.arrival(fee.rate, fee.level)}`);
  } catch (err) { sent = null; X.msg(box, err.message); X.toast(err.message, 'err'); if (err.unsure) again(chain, 6000); } finally {
    S.busy = false; X.setBusy(false); btn.disabled = false;
    if (sent && mine === S) {
      const link = X.txLink(chain, sent);
      X.msg(box, '', 'muted');
      btn.disabled = true;
      box.querySelector('#oldres').innerHTML = `<p class="msg ok">Sent. ${e(K.arrival(fee.rate, fee.level))} ${link ? `<a href="${e(link)}" target="_blank" rel="noopener noreferrer" class="mono">${e(sent.slice(0, 16))}…</a>` : `<span class="mono">${e(sent.slice(0, 16))}…</span>`}</p>`;
      again(chain, 6000);
      X.changed();
    }
  }
}
/** Nach dem Senden nachsehen; solange etwas auf den Block wartet, jede Minute */
function again(chain, ms) {
  clearTimeout(S.timer);
  const mine = S;
  S.timer = setTimeout(async () => {
    if (mine !== S) return;
    if (!S.busy) await look([chain]);
    if (mine === S && steps(S.data[chain]).wait.length) again(chain, 60000);
  }, ms);
}
/** Die Karte eines Schritts -> true, 'again' (die Gebuehr wurde geaendert) oder null */
const askCard = (box, chain, fee, title, lines, details) => K.askFee(fee, (f) => X.confirmCard(box, title, lines, 'Sign and send', { chain, fee: f, details }));
/** `log`: die Zeile in der Activity von Account 1, zu dem alles umzieht */
const sendTx = (box, path, body, chain, log) => K.sendTx(path, body, { chain, log: { n: 0, ...log }, note: (t) => X.msg(box, t, 'wait') });

// Jeder Schritt liefert die Nummer der gesendeten Transaktion, null (abgebrochen) oder 'again'
async function moveCoins({ box, chain, c, d, fee: chosen, old, own, fmt }) {
  const { rate } = chosen;
  const dest = T.scriptOf(c, own.to), ask = (fee) => X.api('/api/old/offer', { chain, addresses: Object.keys(old), to: own.to, fee });
  const helper = { [own.to]: own.keys[own.to] };
  let fee = feeFor(200, rate, d.per_started_kb), o, signed;
  for (let n = 0; n < 6; n++) {
    o = await ask(fee);
    signed = checkMove(o, d, old, helper, dest);
    const want = feeFor(signed.vsize, rate, d.per_started_kb);
    if (fee >= want && fee <= want + 4) break;
    if (n === 5) { if (fee >= want) break; throw new Error('The fee does not settle – please try again.'); }
    fee = want;
  }
  const soft = d.per_started_kb ? o.tx.outputs.filter((x) => x.value < 1000000).length * 1000000 : 0;
  if (o.soft !== soft) throw new Error('The box asks for a higher fee than the chain – nothing sent.');
  if (signed.fee > fee + o.soft + 1000000 * (d.per_started_kb ? 1 : 0) + 6000) throw new Error('The fee is higher than chosen – nothing sent.');
  X.msg(box, '', 'muted');
  const held = new Map(d.held || []), n = o.tx.inputs.filter((i) => held.has(`${i.txid}:${i.vout}`)).length, from = o.tx.inputs.filter((i) => i.address in old).length;
  const what = { runes: 'one coin with runes, on its own', small: 'one inscription on a very small coin, filled up to the dust limit', each: `${count(from, 'coin')}, each whole and on its own`, coins: [n ? `${count(n, 'coin')} with inscriptions, each whole and on its own` : '', from > n ? `${count(from - n, 'free coin')}${from - n > 1 ? ' together' : ''}` : ''].filter(Boolean).join('; ') }[o.step];
  const ok = await askCard(box, chain, chosen, 'Move to your new address?', [['What', what], ['Value', fmt(signed.moved)], ['To', `your ${W.TYPE_NAMES[own.keys[own.to].type]} address`], ['Chain', c.name],
    ['Fee', `${fmt(signed.fee)}${o.soft ? ` – of it ${fmt(o.soft)} because the chain charges extra for very small outputs` : ''}`],
    ...(signed.helped ? [['Fee paid by', 'a free coin of your new address']] : []), ...(o.left ? [['Then still there', `${count(o.left, 'coin')} – next step`]] : [])],
    [['Address', own.to], ['Size', `${signed.vsize} vByte at ${rate} sat/vByte`]]);
  if (ok !== true) return ok;
  return (await sendTx(box, '/api/chainsend', { offer: o.offer, hex: signed.hex }, chain, { kind: 'self', text: 'Moved from your old addresses', addr: own.to, sats: signed.moved - signed.fee, fee: signed.fee })).txid;
}

async function moveOmni({ box, chain, c, s, fee: chosen, old, own, fmt }) {
  const { rate } = chosen;
  const from = s.at.address, to = own.by[s.at.kind], keys = { ...old, ...own.keys };
  if (!to) throw new Error('There is no new address of this type.');
  const req = s.kind === 'nft' ? { fn: 'sendnonfungible', toaddress: to, propertyid: s.id, tokenstart: s.from, tokenend: s.to }
    : s.last ? { fn: 'funded_sendall', toaddress: to, ecosystem: s.eco, feeaddress: own.to } : { fn: 'sendall', toaddress: to, ecosystem: s.eco };
  let fee = 0, o, signed;
  for (let n = 0; n < 5; n++) {
    o = await X.api('/api/omni/offer', { ...req, chain, fromaddress: from, pubkey: old[from].key.pub, fee });
    signed = checkOmni(o, from, to, keys);
    const want = Math.ceil(Math.max(signed.vsize, o.tx.sigop_vsize || 0) * rate) + 1;
    if (o.tx.fee >= want) break;
    fee = want;
  }
  X.msg(box, '', 'muted');
  const what = s.kind === 'nft' ? `${s.name} (#${s.id}), number${s.from === s.to ? ` ${s.from}` : `s ${s.from} – ${s.to}`}` : s.tokens.map((t) => `${t.balance} ${t.name} (#${t.propertyid})`).join(', ');
  const ok = await askCard(box, chain, chosen, 'Move these Omni tokens?', [['What', what], ['To', `your ${W.TYPE_NAMES[s.at.kind]} address (Omni does not know Native SegWit)`], ['Chain', c.name],
    ...(req.fn === 'funded_sendall' ? [['Goes along', `the free coins of the old address, to ${own.to}`]] : []),
    ['Fee', fmt(o.tx.fee)], ...(s.left > 1 ? [['Then still there', `${s.left - 1} more, one per block`]] : [])], [['From', from], ['Address', to], ['Size', `${signed.vsize} vByte at ${rate} sat/vByte`]]);
  if (ok !== true) return ok;
  return (await sendTx(box, '/api/omni/send', { offer: o.offer, hex: signed.hex, chain }, chain, { kind: s.kind === 'nft' ? 'nft' : 'token', text: `${s.kind === 'nft' ? `${s.name} NFTs` : 'Omni tokens'} moved from an old address`, addr: to, fee: o.tx.fee })).txid;
}

/** Freies LTC-20-Guthaben: eine Transfer-Inschrift auf die alte Adresse (bezahlt von der neuen); danach zieht sie mit den
 *  Coins um und bringt den Betrag mit */
async function moveTick({ box, chain, c, d, s, fee: chosen, old, own, acct, fmt }) {
  const t = s.t, seg = W.keyFor(acct, c, 'native'), tap = W.keyFor(acct, c, 'taproot');
  const k = { seg, segScript: `0014${T.hex(seg.h160)}`, tap }, amount = dec18(t.available);
  const text = D.tokenText(chain, 'transfer', { tick: t.tick, amt: amount }), body = new TextEncoder().encode(text), type = 'text/plain;charset=utf-8';
  const o = await X.api('/api/ord/inscribe', { chain, address: own.by.native, x: T.hex(T.xonly(tap.priv).x), content_type: type, body: btoa(String.fromCharCode(...body)), rate: chosen.rate, dest: t.address });
  const signed = D.checkAndSignCommit(o, k, T.commitFor(tap.priv, type, body), false, old[t.address].script);
  X.msg(box, '', 'muted');
  const fees = (o.commit?.fee || 0) + o.reveal.fee;
  const ok = await askCard(box, chain, chosen, `Get ${amount} ${t.tick} ready to move?`, [['What', `${amount} ${t.tick} (${d.token_name})`], ['Chain', c.name], ['Step 1 of 2', 'an inscription on the old address that carries the amount (now)'],
    ['Step 2 of 2', 'that inscription moves to your new address with the coins (after the next block)'], ['Fee', `${fmt(fees)} for both transactions`], ['Goes along', `${fmt(o.postage)} under the inscription – it stays yours`]], [['Paid by', own.by.native]]);
  if (ok !== true) return ok;
  const end = K.begin('Getting tokens ready to move …');   // zwischen beiden Teilen nicht schliessen (LW2)
  const log = { kind: 'token', group: `tick ${o.reveal_offer}`, text: `${amount} ${t.tick} got ready to move`, addr: t.address, fee: fees };
  try {
    if (o.phase !== 'reveal') await sendTx(box, '/api/ord/send', { offer: o.commit_offer, hex: signed.commit.hex }, chain, log);
    try { return (await sendTx(box, '/api/ord/send', { offer: o.reveal_offer, hex: signed.reveal.hex }, chain, log)).txid; } catch (err) {
      throw new Error(`The first half was sent, the second not yet (${err.message}). Press the button again in a moment – it is finished then, nothing is lost.`);
    }
  } finally { end(); }
}
