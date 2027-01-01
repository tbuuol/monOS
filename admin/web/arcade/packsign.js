// Karten-Packs: was die Seite selbst rechnet, prueft und unterschreibt (Nutzer 2026-12-31, Plan nft-packs). Keine Oberflaeche, keine Fragen.
//
// Ein Pack ist EINE Transaktion mit genau fuenf Kindern des Haupt-Scripts. Der Kaeufer zahlt auf ein Taproot-Skript, in dem die fuenf Karten
// schon stehen, und unterschreibt gleich das Pack dazu (SIGHASH_ALL|ANYONECANPAY): alle Ausgaenge stehen damit fest, nur die Muenze des
// Haupt-Scripts legt der Signierdienst der Box spaeter dazu. Gleich gebaut wie chaind/packsign/src/pack.rs - Aenderungen immer in beiden.
import * as W from './wallet.js?v=19';
import * as T from './ordtx.js?v=5';
import * as C from './crypto.js?v=18';

export const CARDS = 5, POSTAGE = 10000;
/** Der Inhalt jeder Karte, Byte fuer Byte wie freigegeben */
export const MINT = '<!doctype html><meta charset="utf-8"><body><script src="/content/PARENT_ID"></script>';
const TYPE = 'text/html;charset=utf-8', ALL_ACP = 0x81, SEQ = 0xffffffff;
const te = new TextEncoder(), no = (t) => { throw new Error(`${t} – nothing signed.`); };
/** Wie ord eine Zahl schreibt: das kleinste Byte zuerst, ohne Nullen am Ende */
const small = (n) => { const o = []; for (let v = n; v > 0; v = Math.floor(v / 256)) o.push(v % 256); return Uint8Array.from(o); };

/** Das Skript mit den fuenf Umschlaegen; `back`: so viel liegt auf der Muenze des Haupt-Scripts (Ausgang 0), danach zaehlen die Zeiger */
export function script(x, parent, back) {
  const m = /^([0-9a-f]{64})i(0|[1-9]\d{0,8})$/.exec(parent);
  if (!m) no('The box names no main script');
  const from = C.concatBytes(T.unhex(m[1]).reverse(), small(Number(m[2]))), html = te.encode(MINT.replace('PARENT_ID', parent));
  const tag = (n, v) => [Uint8Array.of(1, n), T.push(v)], parts = [T.push(x), Uint8Array.of(0xac)];
  for (let k = 0; k < CARDS; k++) parts.push(Uint8Array.of(0, 0x63), T.push(te.encode('ord')), ...tag(1, te.encode(TYPE)), ...(k ? tag(2, small(back + k * POSTAGE)) : []), ...tag(3, from), Uint8Array.of(0), T.push(html), Uint8Array.of(0x68));
  return C.concatBytes(...parts);
}

/** Prueft Zahlung und Pack gegen die eigene Rechnung und unterschreibt beide. `o`: die Antwort von /api/packs/offer, `k`: steps.js keysOf,
 *  `price`: was auf dem Knopf stand, `rate`: der Satz fuer die Gebuehr -> {hex, vsize, txid, sig} */
export function checkAndSign(o, k, { parent, price, rate }) {
  const q = o.pack, outs = q?.outputs || [], tx = o.tx;
  if (o.price !== price || q?.parent !== parent) no('The box offered another price or another collection');
  if (!outs.every((x) => Number.isSafeInteger(x.value) && x.value > 0 && /^([0-9a-f]{2})+$/.test(x.script)) || outs.length !== 1 + CARDS + (price ? 1 : 0)) no('The pack does not hold exactly five cards');
  if (outs.slice(1, 1 + CARDS).some((x) => x.script !== k.segScript || x.value !== POSTAGE)) no('The cards would not all come to your address');
  if (price && outs[1 + CARDS].value !== price) no('The pack pays another price');
  const { x } = T.xonly(k.tap.priv), s = script(x, parent, outs[0].value), leaf = T.tapLeaf(s), y = T.tweak(x, leaf);
  const control = C.concatBytes(Uint8Array.of(0xc0 | y.parity), x), payTo = C.concatBytes(Uint8Array.of(0x51, 0x20), y.x);
  if (q.script !== T.hex(s) || q.control !== T.hex(control) || q.pay_to !== T.hex(payTo)) no('The cards of the box are not the ones this page knows');

  // die Zahlung: eigene Muenzen, Ausgang 0 = genau das Pack mit seiner Gebuehr, der Rest zurueck
  if (!tx.inputs.length || tx.inputs.some((i) => i.script !== k.segScript)) no('The box offered coins that are not on your SegWit address');
  if (tx.outputs[0]?.script !== q.pay_to || tx.outputs[0].value !== q.value || tx.outputs.length > 2 || tx.outputs.slice(1).some((z) => z.script !== k.segScript)) no('The payment goes somewhere else');
  if (tx.together && tx.inputs.some((i) => i.sequence !== SEQ)) no('The payment could still be replaced');
  const txid = T.txid({ version: tx.version, locktime: tx.locktime, inputs: tx.inputs, outputs: tx.outputs.map((z) => ({ value: z.value, script: T.unhex(z.script) })) });
  const pack = { version: 2, locktime: 0, outputs: outs.map((z) => ({ value: z.value, script: T.unhex(z.script) })),
    inputs: [{ txid: '00'.repeat(32), vout: 0, sequence: SEQ, witness: [new Uint8Array(72), new Uint8Array(33)] }, { txid, vout: 0, sequence: SEQ, witness: [new Uint8Array(65), s, control] }] };
  const size = Math.ceil(T.weight(pack) / 4), fee = q.value - outs.slice(1).reduce((a, z) => a + z.value, 0);
  if (fee !== q.fee || fee !== size * Math.max(1, Math.ceil(rate))) no('The fee of the pack does not add up');
  const sig = T.signSchnorr(T.sighash(pack, 1, [null, { value: q.value, script: payTo }], ALL_ACP, leaf), k.tap.priv);
  return { ...W.signMeasured(tx, k.seg, 'native'), txid, sig: T.hex(sig) + ALL_ACP.toString(16) };
}
