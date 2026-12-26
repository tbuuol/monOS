// MoonBrix auf Litecoin Testnet4 und Litecoin main aktivieren (Nutzer 2026-12-20; tLTC zuerst, "damit wir vorher
// pruefen koennen ob es mit Ordinals kollidiert"): nur sichtbar fuer das Konto mit dem Namen tbuuol.lwq,
// gesendet wird nur auf Klick (die Aktivierung schickt der Nutzer selbst). Befehl 0 im OP_RETURN oder, wenn zu gross, im Taproot-Umschlag (Commit +
// Reveal) von der Native-SegWit-Adresse des Kontos auf Litecoin; wer zuerst gueltig aktiviert, ist Protokoll-Besitzer
// (der Absender = wer den Commit bezahlt hat). Text und Genesis-Blockhash sind fest (Spec 4), kein Verweis auf
// "Mono was here" (nur Kotia). Preise in LTC, Vorschlag 1 / 0,1 / 0,01 / 0,001 (Nutzer), im Formular aenderbar.
// Gesendet wird erst, wenn MoonBrix die Kette bis zur Spitze gelesen hat: vorher ist nicht sicher, dass noch keine
// andere Aktivierung steht.
import * as U from './upload.js?v=17';

let X = null;
export function setup(ctx) { X = ctx; }

export const OWNER_NAME = 'tbuuol.lwq';
// Text = "MoonBrix on <chain> activated" mit dem Namen der Kette genau wie in chaind (moonbrix/src/lib.rs)
const NETS = [
  { net: 'ltctest', name: 'Litecoin Testnet4', unit: 'tLTC', genesis: '4966625a4b2851d9fdee139e56211a0d88575f59ed816ff5e6a63deb4e3e29a0', money: 'Testnet coins.', armed: true },
  { net: 'ltc', name: 'Litecoin', unit: 'LTC', genesis: '12a765e31ffd4059bada1e25190f6e98c99d9714d334efa41a195a7e7e04bfe2', money: 'REAL MONEY.', armed: true },
  // Bitcoin (Nutzer 2026-12-25)
  { net: 'btctest', name: 'Bitcoin Testnet4', unit: 'tBTC', genesis: '00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043', money: 'Testnet coins.', armed: true },
  { net: 'btc', name: 'Bitcoin', unit: 'BTC', genesis: '000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f', money: 'REAL MONEY.', armed: true },
];
const PRICES = [[1, 100000000], [4, 10000000], [5, 1000000], [7, 100000]];

const e = (s) => X.esc(s);
const coin = (v, u) => `${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')} ${u}`;
const priceLines = (p, u) => p.map(([l, v], i) => [i + 1 < p.length ? `${l}–${p[i + 1][0] - 1} characters` : `from ${l} characters`, coin(v, u)]);

function readPrices(box) {
  const prices = box.querySelector('[data-f="pr"]').value.split('\n').map((x) => x.trim()).filter(Boolean).map((x) => {
    const m = /^(\d{1,3})\s*:\s*(\d+(?:[.,]\d{1,8})?)$/.exec(x);
    if (!m || Number(m[1]) < 1 || Number(m[1]) > 255) throw new Error(`Not a price line: “${x}” (e.g. 4: 0.1)`);
    const [a, b = ''] = m[2].replace(',', '.').split('.');
    return [Number(m[1]), Number(BigInt(a) * 100000000n + BigInt((b + '00000000').slice(0, 8)))];
  });
  if (!prices.length || prices[0][0] !== 1 || prices.some(([l], i) => i && l <= prices[i - 1][0])) throw new Error('Prices: at least one line, starting at length 1, lengths rising.');
  return prices;
}

/** Die Karte der gewaehlten Kette zeichnen (nur tLTC bzw. Litecoin, Nutzer 2026-12-20): leer fuer jede andere Kette
 *  und jedes andere Konto */
export async function draw(el) {
  if (!el) return;
  const n = NETS.find((x) => x.net === X.chain());
  if (!n) { el.innerHTML = ''; return; }
  const m = await X.loadMine().catch(() => null);
  if (!m || m.shown !== OWNER_NAME || X.chain() !== n.net) { el.innerHTML = ''; return; }
  if (!el.querySelector(`[data-mbl="${n.net}"]`)) el.innerHTML = `<div data-mbl="${n.net}"></div>`;
  await card(el.querySelector(`[data-mbl="${n.net}"]`), n);
}

async function card(el, n) {
  let st;
  try { st = await X.mb('mb_status', [], n.net); } catch (err) { el.innerHTML = `<div class="box"><h2>MoonBrix · ${e(n.name)}</h2><p class="msg err">Status not readable: ${e(err.message)}</p></div>`; return; }
  const a = st?.activation, h = st?.height ?? 0, tip = st?.tip ?? null;
  const caught = tip != null && h >= tip;
  // aktiviert: keine Karte mehr (Nutzer 2026-12-21: nur zeigen, solange MoonBrix auf der Kette noch nicht aktiv ist)
  if (a) { el.innerHTML = ''; return; }
  if (el.querySelector('.mblbox')) {   // steht schon: nur den Stand erneuern (Eingaben bleiben)
    el.querySelector('.mblst').textContent = stateText(n, h, tip, caught);
    el.querySelector('.mblgo').disabled = !caught || !n.armed;
    return;
  }
  el.innerHTML = `<div class="box mblbox"><h2>Activate MoonBrix <span class="hx">${e(n.name)}</span></h2>
    <p class="muted">Only you see this card (${OWNER_NAME}). There is exactly one activation per chain: the first valid one wins, its sender becomes the protocol owner. Sent from your ${e(n.name)} SegWit address in one OP_RETURN; what is too large for it on this chain goes in a Taproot envelope (commit + reveal). ${n.money}</p>
    <p class="muted small mblst">${e(stateText(n, h, tip, caught))}</p>
    <div class="kv"><span>Text</span><b>MoonBrix on ${e(n.name)} activated</b><span>Genesis block</span><span class="mono brk">${n.genesis}</span><span>Sender</span><span class="mono brk" data-f="from">(locked – unlock the page)</span></div>
    <label>Fee address (TLD prices are paid here)</label><input data-f="fee" spellcheck="false" placeholder="your ${e(n.name)} address">
    <label>Prices: one line each, “from length: price in ${n.unit}”</label>
    <textarea data-f="pr" rows="4" spellcheck="false">${PRICES.map(([l, v]) => `${l}: ${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')}`).join('\n')}</textarea>
    <label>Message (optional, stays forever)</label><input data-f="msg" maxlength="200">
    <label>Fee rate (sat/vByte)</label><div class="inrow"><input data-f="rate" inputmode="decimal" spellcheck="false"><button type="button" class="link hidden" data-f="use">Use suggestion</button></div>
    <p class="muted small" data-f="hint">Loading fee level …</p>
    <div class="row"><button type="button" class="mblgo"${caught && n.armed ? '' : ' disabled'}>Activate MoonBrix on ${e(n.name)}</button></div>${n.armed ? '' : '<p class="muted small">Not armed yet: the button stays off until it is switched on.</p>'}</div>`;
  const box = el.querySelector('.mblbox');
  feeLevel(box, n);
  box.querySelector('.mblgo').onclick = () => send(box, n).catch((err) => X.msg(box, err.message));
  showSender(box, n).catch(() => {});
}

/** Den Absender gleich zeigen, wenn die Seite entsperrt ist (Nutzer 2026-12-20) */
async function showSender(box, n) {
  if (!X.acct()) return;
  await X.loadParams();
  ready();
  box.querySelector('[data-f="from"]').textContent = U.senderOn(n.net);
}

function ready() {
  U.setup({ api: X.api, esc: X.esc, msg: X.msg, toast: X.toast, confirmCard: X.confirmCard, unlock: X.unlock, mbSend: X.mbSend, acct: X.acct, chainParams: X.chainParams });
}

function stateText(n, h, tip, caught) {
  if (tip == null) return `MoonBrix has read ${n.name} up to block ${h}.`;
  return caught ? `MoonBrix has read ${n.name} up to the tip (block ${tip}): not activated yet.` : `MoonBrix is still reading ${n.name}: block ${h} of ${tip}. Sending opens once it is at the tip.`;
}

/** Der Gebuehrensatz (Nutzer 2026-12-25): vorausgefuellt mit dem Vorschlag fuer den naechsten Block, frei aenderbar */
async function feeLevel(box, n) {
  const f = (k) => box.querySelector(`[data-f="${k}"]`);
  let h;
  try { h = await X.api(`/api/feehint?chain=${n.net}`); } catch { f('hint').textContent = 'No fee level – enter a rate.'; return; }
  const sug = Math.max(h.suggest || 0, h.min);
  if (!f('rate').value) f('rate').value = String(sug);
  f('hint').textContent = `At least ${h.min} sat/vByte, suggested ${sug}.${h.note ? ` ${h.note}` : ''}`;
  f('use').classList.remove('hidden');
  f('use').onclick = () => { f('rate').value = String(sug); };
}
function readRate(box) {
  const v = box.querySelector('[data-f="rate"]').value.trim().replace(',', '.');
  if (!/^\d+(\.\d{1,3})?$/.test(v) || Number(v) <= 0) throw new Error('Fee rate: a number above 0, e.g. 0.5');
  return Number(v);
}

async function send(box, n) {
  if (!n.armed) { X.msg(box, `Activation on ${n.name} is not armed yet.`); return; }
  if (!await X.unlock(box)) return;
  await X.loadParams();
  ready();
  const from = U.senderOn(n.net);
  box.querySelector('[data-f="from"]').textContent = from;
  const feeIn = box.querySelector('[data-f="fee"]');
  if (!feeIn.value.trim()) feeIn.value = from;
  const fee = feeIn.value.trim();
  const prices = readPrices(box), rate = readRate(box);
  await X.checkDust(n.net, fee, prices, n.unit);
  const message = box.querySelector('[data-f="msg"]').value;
  // kurz vor dem Senden noch einmal: steht schon eine Aktivierung, hat MoonBrix bis oben gelesen?
  const st = await X.mb('mb_status', [], n.net);
  if (st?.activation) { X.msg(box, `MoonBrix is already active on ${n.name}.`); return card(box.parentElement, n); }
  if (st?.tip == null || st.height < st.tip) { X.msg(box, `MoonBrix is still reading ${n.name} (block ${st?.height} of ${st?.tip}) – try again at the tip.`); return; }
  const c = { cmd: 'activate', text: `MoonBrix on ${n.name} activated`, genesis: n.genesis, fee, prices, message };
  const txid = await U.sendCmd(n.net, box, c, `Activate MoonBrix on ${n.name}?`,
    [['Protocol owner', from], ['Fee address', fee], ...priceLines(prices, n.unit), ...(message ? [['Message', message]] : [])], { rate });
  if (txid) { X.msg(box, `Activation sent (${txid}) – MoonBrix is active once it is in a block.`, 'ok'); X.toast(`MoonBrix activation on ${n.name} sent.`); }
}
