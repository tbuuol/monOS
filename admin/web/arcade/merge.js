// Coins einer Adresse zusammenlegen (Nutzer 2026-12-26): alle freien Coins gehen in einer oder mehreren Transaktionen an
// dieselbe Adresse zurueck, je Transaktion bleibt ein Coin. Die Box baut die Pakete (/api/chainmerge), diese Seite prueft
// jedes gegen die eigene Adresse, signiert, misst die Groesse und rechnet daraus die Gebuehr; gesendet wird erst nach EINER
// Bestaetigung fuer alle zusammen, ueber /api/chainsend. Coins mit Inscription oder Runes und unreife bleiben liegen.
import * as W from './wallet.js?v=15';
import * as T from './ordtx.js?v=3';

let X = null;   // Helfer aus app.js (api, esc, pep, msg, toast, confirmCard, unlock, acct, chainParams, setBusy, changed)
export function setup(x) { X = x; }
const e = (s) => X.esc(s);
const count = (n, one) => `${n.toLocaleString('en-US')} ${one}${n === 1 ? '' : 's'}`;

/** Gemint und noch nicht reif (die Reife der Kette steht am Coin) */
export const unripe = (c) => !!c.coinbase && !!c.maturity && c.confirmations < c.maturity;
/** Was ein Zusammenlegen nehmen darf: im Block, reif, nichts darauf */
export const free = (c) => (c.confirmations > 0 || (c.confirmations == null && c.height > 0)) && !unripe(c) && !c.held && !(c.pegout && c.confirmations < c.pegout_maturity);

/** Den Knopf ueber die Coin-Liste setzen; `at`: {chain, address, type, unit}. Ein offener Kasten bleibt stehen */
export function draw(el, at, coins) {
  if (!el || el.dataset.busy) return;
  const n = at ? coins.filter(free).length : 0, id = at ? `${at.chain} ${at.address}` : '';
  if (n < 2) { el.innerHTML = ''; el.dataset.id = ''; return; }
  if (el.dataset.id === id) { const b = el.querySelector('#mgopen'); if (b) b.textContent = `Merge ${count(n, 'coin')} …`; return; }
  el.dataset.id = id;
  el.innerHTML = `<div class="row"><button type="button" class="alt sm" id="mgopen">Merge ${e(count(n, 'coin'))} …</button></div><div id="mgin" class="hidden"></div>`;
  el.querySelector('#mgopen').onclick = () => { const b = el.querySelector('#mgin'); if (b.classList.toggle('hidden')) b.innerHTML = ''; else form(el, b, at); };
}

function form(el, box, at) {
  box.innerHTML = `<p class="muted small">All free coins of this address go back to the same address as one coin (many coins: one per transaction). Your balance only drops by the fee.</p>
    <label for="mgfee">Fee (sat/vByte)</label><div class="inrow"><input id="mgfee" inputmode="decimal" autocomplete="off"><button type="button" class="link hidden" id="mguse">Use suggestion</button></div>
    <p class="muted small" id="mghint">Loading fee level …</p><div class="row"><button type="button" id="mggo">Next</button></div>`;
  const i = box.querySelector('#mgfee'), hint = box.querySelector('#mghint'), use = box.querySelector('#mguse');
  let min = 0;
  X.api(`/api/feehint?chain=${encodeURIComponent(at.chain)}`).then((h) => {
    min = h.min || 1;
    if (!i.value) i.value = String(min);
    hint.textContent = `At least ${min} sat/vByte.${h.suggest > min ? ` Suggested for the next block: ${h.suggest} sat/vByte.` : ''} Merging can wait: the minimum is usually enough.`;
    if (h.suggest > min) { use.classList.remove('hidden'); use.onclick = () => { i.value = String(h.suggest); }; }
  }).catch(() => { hint.textContent = 'No fee level – please enter a rate.'; });
  box.querySelector('#mggo').onclick = async () => {
    const t = i.value.trim().replace(',', '.'), rate = Number(t), go = box.querySelector('#mggo');
    if (!/^\d+(\.\d{1,3})?$/.test(t) || !(rate > 0)) return X.msg(box, 'Fee: a number above 0, e.g. 1.');
    if (rate < min) return X.msg(box, `The fee must be at least ${min} sat/vByte (otherwise the node will not take it).`);
    el.dataset.busy = '1'; go.disabled = true; X.setBusy(true);
    try { if (await merge(box, at, rate)) { el.innerHTML = ''; el.dataset.id = ''; } } catch (err) { X.msg(box, err.message); X.toast(err.message, 'err'); } finally { delete el.dataset.busy; go.disabled = false; X.setBusy(false); }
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
export const feeOf = (vsize, inputs, rate, kind) => Math.ceil((vsize + Math.ceil(3 * Math.sqrt(inputs)) / (kind === 'legacy' ? 1 : 4)) * rate) + 1;

async function merge(box, at, rate) {
  if (!await X.unlock(box)) return false;
  X.msg(box, 'Building the transactions …', 'wait');
  const c = (X.chainParams()?.chains || []).find((x) => x.chain === at.chain), key = W.keyFor(X.acct().words, c, at.type);
  if (W.addressOf(c, at.type, key) !== at.address) throw new Error('This address does not match your words – nothing sent.');
  const script = T.scriptOf(c, at.address);
  const now = await X.api(`/api/coins?chain=${encodeURIComponent(at.chain)}&addr=${encodeURIComponent(at.address)}`);
  const held = new Set(now.coins.filter((x) => x.held).map((x) => `${x.txid}:${x.vout}`));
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
  const m = o.packs.length, coins = o.packs.reduce((a, p) => a + p.tx.inputs.length, 0), fee = o.packs.reduce((a, p) => a + p.tx.fee, 0), size = signed.reduce((a, s) => a + s.vsize, 0);
  const sum = o.packs.reduce((a, p) => a + p.tx.outputs[0].value, 0);
  const stay = [o.left ? `${count(o.left, 'more coin')} (merge again afterwards)` : '', o.young ? `${count(o.young, 'coin')} not mature yet` : '', o.held_coins ? `${count(o.held_coins, 'coin')} with ${o.held_what}` : '', o.held_unchecked ? `${count(o.held_unchecked, 'coin')} not checked for inscriptions yet` : ''].filter(Boolean);
  const warn = [o.blind ? 'Inscriptions are NOT recognized on this chain: if one of these coins carries an inscription or a rune, merging can lose it.' : '', o.testnet ? '' : `REAL MONEY on ${c.name}.`].filter(Boolean).join(' ');
  const ok = await X.confirmCard(box, `Merge ${count(coins, 'coin')} into ${m}?`, [['Chain', c.name], ['Address', at.address], ['Transactions', String(m)], ['Coins after', `${m} (together ${X.pep(sum)} ${o.unit})`],
    ['Size', `${size.toLocaleString('en-US')} vByte`], ['Fee', `${X.pep(fee)} ${o.unit} (${rate} sat/vByte${m > 1 ? ', all together' : ''})`], ...(stay.length ? [['Stays as it is', stay.join('; ')]] : [])], m > 1 ? `Send all ${m}` : 'Send', warn);
  if (!ok) { X.msg(box, 'Cancelled.', 'muted'); return false; }
  for (let k = 0; k < m; k++) {
    if (m > 1) X.msg(box, `Sending ${k + 1} of ${m} …`, 'wait');
    try { await X.api('/api/chainsend', { offer: o.packs[k].offer, hex: signed[k].hex }); } catch (err) {
      if (k) X.changed();
      throw new Error(m > 1 ? `${k} of ${m} sent, then: ${err.message} – the other coins are untouched, you can merge them again.` : err.message);
    }
  }
  X.toast(`Merged ${count(coins, 'coin')} – ${m === 1 ? 'one coin' : `${m} coins`} with the next block.`);
  X.changed();
  return true;
}
