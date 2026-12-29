// Coins einer Adresse zusammenlegen (Nutzer 2026-12-26): alle freien Coins gehen in einer oder mehreren Transaktionen an
// dieselbe Adresse zurueck, je Transaktion bleibt ein Coin. Die Box baut die Pakete (/api/chainmerge), diese Seite prueft
// jedes gegen die eigene Adresse, signiert, misst die Groesse und rechnet daraus die Gebuehr; gesendet wird erst nach EINER
// Bestaetigung fuer alle zusammen, ueber /api/chainsend. Coins mit Inscription oder Runes und unreife bleiben liegen.
import * as W from './wallet.js?v=19';
import * as T from './ordtx.js?v=5';
import * as K from './kit.js?v=6';

let X = null;   // Helfer aus app.js (api, esc, pep, msg, toast, confirmCard, unlock, acct, many, chainParams, setBusy, changed)
export function setup(x) { X = x; }
const count = (n, one) => `${n.toLocaleString('en-US')} ${one}${n === 1 ? '' : 's'}`;

/** Gemint und noch nicht reif (die Reife der Kette steht am Coin) */
export const unripe = (c) => !!c.coinbase && !!c.maturity && c.confirmations < c.maturity;
/** Was ein Zusammenlegen nehmen darf: im Block, reif, nichts darauf */
export const free = (c) => (c.confirmations > 0 || (c.confirmations == null && c.height > 0)) && !unripe(c) && !c.held && !(c.pegout && c.confirmations < c.pegout_maturity);

/** So viele Coins lassen sich zusammenlegen */
export const able = (coins) => coins.filter(free).length;
/** Unter der Zeile "4 coins on this address" (app.js) das Formular auf- und zuklappen; `at`: {chain, address, type} */
export function toggle(el, at) {
  if (el.dataset.busy) return;
  const id = `${at.chain} ${at.address}`, open = el.dataset.id === id && !!el.firstElementChild;
  el.replaceChildren(); el.dataset.id = open ? '' : id;
  if (!open) form(el, at);
}
/** Eine andere Adresse, oder es gibt nichts mehr zusammenzulegen: das Formular geht zu, ausser es sendet gerade */
export function leave(el, id = '') { if (el && !el.dataset.busy && el.dataset.id !== id) { el.replaceChildren(); el.dataset.id = ''; } }

function form(el, at) {
  el.innerHTML = `<div id="mgin"><p class="muted small">All free coins of this address become one coin on the same address (${at.type === 'pq' ? 'one per transaction, and at most 26 coins fit into each' : 'very many: one per transaction'}). Your balance only drops by the fee. It is not urgent, so a lower fee is fine too.</p>
    <div id="mgfeel"></div><div class="row"><button type="button" id="mggo">Next</button><button type="button" class="link" id="mgno">Cancel</button></div></div>`;
  const box = el.firstElementChild, q = (s) => box.querySelector(s), go = q('#mggo');
  const f = K.feeLine(q('#mgfeel'), { id: 'mgfee', chain: at.chain });
  q('#mgno').onclick = () => toggle(el, at);
  go.onclick = async () => {
    let fee;
    try { fee = { rate: f.rate(), level: f.level() }; } catch (err) { f.open(); return X.msg(box, err.message); }
    el.dataset.busy = '1'; go.disabled = true; X.setBusy(true);
    try { if (await merge(box, at, fee, (rate) => K.put(f.input, String(rate)))) { el.replaceChildren(); el.dataset.id = ''; } } catch (err) { X.msg(box, err.message); X.toast(err.message, 'err'); } finally { delete el.dataset.busy; go.disabled = false; X.setBusy(false); }
  };
}

/** Prueft die Pakete der Box: nur eigene Coins, keiner doppelt, keiner mit etwas darauf, je Transaktion genau ein Ausgang
 *  zurueck an dieselbe Adresse und eine Gebuehr, die aufgeht. `held`: "txid:vout" der gesperrten Coins */
export function check(packs, script, held) {
  const no = (why) => { throw new Error(`${why} – nothing signed.`); }, seen = new Set();
  if (!packs.length) no('The box offered nothing');
  for (const { tx } of packs) {
    if (tx.inputs.length < 2 || tx.outputs.length !== 1) no('This is not a merge');
    if (tx.outputs[0].script !== script) no('The box offered another recipient');
    for (const i of tx.inputs) {
      const id = `${i.txid}:${i.vout}`;
      if (i.script !== script) no('The box offered coins that are not on this address');
      if (seen.has(id)) no('The box offered a coin twice');
      if (held.has(id)) no('A coin that is held back would be spent');
      seen.add(id);
    }
    const fee = tx.inputs.reduce((a, i) => a + i.amount, 0) - tx.outputs[0].value;
    if (!(tx.outputs[0].value > 0) || fee !== tx.fee || fee < 0) no('The fee does not add up');
  }
}

const breathe = () => new Promise((r) => setTimeout(r, 0));
/** Gebuehr fuer die gemessene Groesse. Eine Signatur ist mal ein Byte laenger, mal kuerzer: bei Hunderten Eingaengen braucht
 *  es einen kleinen Rand, sonst liegt die naechste Signatur knapp unter dem Satz (unter dem Mindestsatz nimmt sie keiner) */
export const feeOf = (vsize, inputs, rate, kind) => Math.ceil((vsize + Math.ceil(3 * Math.sqrt(inputs)) / (kind === 'legacy' || kind === 'pq' ? 1 : 4)) * rate) + 1;

/** `fee`: {rate, level}; `took(rate)`: die Gebuehr wurde in der Karte geaendert -> true, wenn alles gesendet ist */
async function merge(box, at, fee, took) {
  if (!await X.unlock(box)) return false;
  X.msg(box, 'Building the transactions …', 'wait');
  const c = (X.chainParams()?.chains || []).find((x) => x.chain === at.chain), key = W.keyFor(X.acct(), c, at.type);
  if (W.addressOf(c, at.type, key) !== at.address) throw new Error('This address does not belong to the open account – nothing sent.');
  const script = T.scriptOf(c, at.address);
  const now = await X.api(`/api/coins?chain=${encodeURIComponent(at.chain)}&addr=${encodeURIComponent(at.address)}`);
  const held = new Set(now.coins.filter((x) => x.held).map((x) => `${x.txid}:${x.vout}`));
  let o, signed;
  for (let ok = 'again'; ok === 'again';) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
    [o, signed] = await build(box, at, key, script, held, fee.rate);
    ok = await ask(box, at, c, o, signed, fee);
    if (!ok) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return false; }
    if (ok === 'again') took(fee.rate);
  }
  const m = o.packs.length, coins = o.packs.reduce((a, p) => a + p.tx.inputs.length, 0), end = K.begin('Merging coins …');
  // alle Pakete zusammen sind eine Zeile in der Activity
  const log = { kind: 'merge', group: `merge ${o.packs[0].offer}`, n: X.acct().n || 0, text: `${count(coins, 'coin')} merged into ${m === 1 ? 'one' : m}`, fee: o.packs.reduce((a, p) => a + p.tx.fee, 0) };
  try {
    for (let k = 0; k < m; k++) {
      if (m > 1) { X.msg(box, `Sending ${k + 1} of ${m} …`, 'wait'); end.say(`Merging coins: ${k + 1} of ${m} …`); }
      try { await K.sendTx('/api/chainsend', { offer: o.packs[k].offer, hex: signed[k].hex }, { chain: at.chain, log, note: (t) => X.msg(box, t, 'wait') }); } catch (err) {
        if (k || err.unsure) X.changed();
        throw new Error(m > 1 ? `${k} of ${m} went out. Then: ${err.message}${err.unsure ? '' : ' The other coins are untouched, you can merge them again.'}` : err.message);
      }
    }
  } finally { end(); }
  X.toast(`Merged ${count(coins, 'coin')} into ${m === 1 ? 'one' : m}. ${K.arrival(fee.rate, fee.level)}`);
  X.changed();
  return true;
}

/** Die Pakete so lange bauen lassen, bis jede Gebuehr zur gemessenen Groesse passt -> [Antwort der Box, signierte Pakete] */
async function build(box, at, key, script, held, rate) {
  let fees = [], o, signed, done = false;
  for (let n = 0; n < 6 && !done; n++) {
    o = await X.api('/api/chainmerge', { chain: at.chain, from: at.address, fees });
    check(o.packs, script, held);
    signed = [];
    for (const p of o.packs) {
      X.msg(box, `Signing transaction ${signed.length + 1} of ${o.packs.length} (${count(p.tx.inputs.length, 'coin')}) …`, 'wait');
      await breathe();
      signed.push(W.signMeasured(p.tx, key, o.kind));
    }
    done = o.packs.every((p, k) => p.offer && p.tx.fee >= Math.ceil(signed[k].vsize * rate));
    fees = o.packs.map((p, k) => feeOf(signed[k].vsize, p.tx.inputs.length, rate, o.kind));
  }
  if (!done) throw new Error('The fee could not be settled (the coins keep changing) – please try again.');
  X.msg(box, '', 'muted');
  return [o, signed];
}

/** Eine Karte fuer alle Pakete zusammen -> true, 'again' oder null */
function ask(box, at, c, o, signed, fee) {
  const m = o.packs.length, coins = o.packs.reduce((a, p) => a + p.tx.inputs.length, 0), paid = o.packs.reduce((a, p) => a + p.tx.fee, 0), size = signed.reduce((a, s) => a + s.vsize, 0);
  const sum = o.packs.reduce((a, p) => a + p.tx.outputs[0].value, 0);
  const stay = [o.left ? `${count(o.left, 'more coin')} (merge again afterwards)` : '', o.young ? `${count(o.young, 'coin')} not mature yet` : '', o.held_coins ? `${count(o.held_coins, 'coin')} with ${o.held_what}` : '', o.held_unchecked ? `${count(o.held_unchecked, 'coin')} not checked for inscriptions yet` : ''].filter(Boolean);
  const warn = o.blind ? 'Inscriptions are NOT recognized on this chain: if one of these coins carries an inscription or a rune, merging can lose it.' : '';
  return K.askFee(fee, (f) => X.confirmCard(box, `Merge ${count(coins, 'coin')} into ${m === 1 ? 'one' : m}?`, [['Coins after', `${m === 1 ? 'one' : m} (${m === 1 ? '' : 'together '}${X.pep(sum)} ${o.unit})`],
    ['Fee', `${X.pep(paid)} ${o.unit}${m > 1 ? ' for all together' : ''}`], ['Chain', c.name], ...(X.many() ? [['From', `Account ${(X.acct().n || 0) + 1}`]] : []), ...(stay.length ? [['Stays as it is', stay.join('; ')]] : [])], m > 1 ? `Sign and send all ${m}` : 'Sign and send',
    { chain: at.chain, warn, fee: f, details: [['Address', at.address], ['Transactions', String(m)], ['Size', `${size.toLocaleString('en-US')} vByte at ${fee.rate} sat/vByte`]] }));
}
