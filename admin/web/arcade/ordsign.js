// Ordinals, Inschriften, LTC-20 und Runes: was die Seite selbst rechnet, prueft und unterschreibt (aus ord.js herausgeloest, Paket 6).
// Keine Oberflaeche, keine Fragen an die Box: hinein geht ein Angebot der Box, heraus die unterschriebene Transaktion oder ein
// Fehler mit Satz ("nothing signed"). Benutzt von ord.js, oldaddr.js und den Vorhaben (steps.js).
import * as W from './wallet.js?v=17';
import * as T from './ordtx.js?v=3';
import * as C from './crypto.js?v=17';

// ------------------------------------------------------------------ Commit und Reveal
/** Prueft das Angebot der Box gegen die eigene Rechnung, signiert Commit und Reveal. `parent`: id ...i0 einer eigenen
 *  Einschreibung (LTC-20 Self-Mint, Nutzer 2026-12-20): Tag 3 = ihre txid (interne Reihenfolge), ihr Coin ist der zweite
 *  Eingang des Reveals und kommt als zweiter Ausgang unveraendert zurueck */
export function checkAndSign(o, k, ctype, body, parent = null) {
  const tags = parent ? [[3, parentTag(parent)]] : [];
  return checkAndSignCommit(o, k, T.commitFor(k.tap.priv, ctype, body, tags), !!parent);
}

export function parentTag(id) {
  if (!/^[0-9a-f]{64}i0$/.test(id)) throw new Error('A parent must be an inscription id ending in i0.');
  return T.unhex(id.slice(0, 64)).reverse();
}

/** Dasselbe fuer jeden Umschlag, den der Taproot-Schluessel des Kontos signiert (z. B. MoonBrix, upload.js) */
// (`dest`: Skript einer eigenen alten Arcade-Adresse, auf die der Reveal geht, oldaddr.js)
export function checkAndSignCommit(o, k, commit, withParent = false, dest = k.segScript) {
  const spk = T.hex(commit.scriptPubKey);
  const c = o.commit, r = o.reveal;
  const asTx = (t) => ({ version: t.version, locktime: t.locktime, inputs: t.inputs.map((i) => ({ txid: i.txid, vout: i.vout, sequence: i.sequence })), outputs: t.outputs.map((x) => ({ value: x.value, script: T.unhex(x.script) })) });
  let commitSigned = null;
  if (o.phase === 'reveal') {
    // a commit for this content waits already (found by the box at our own commit address): only the reveal
    if (r.inputs.length !== (withParent ? 2 : 1) || r.inputs[0].script !== spk) throw new Error('The reveal does not spend your commit for this content – nothing signed.');
  } else {
    if (!c.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
    if (c.outputs[0]?.script !== spk) throw new Error('The commit address of the box does not match your key and content – nothing signed.');
    if (c.outputs.slice(1).some((x) => x.script !== k.segScript) || c.outputs.length > 2) throw new Error('The commit pays somewhere else – nothing signed.');
    const ctx = asTx(c);
    if (T.txid(ctx) !== o.commit_txid || r.inputs.length !== (withParent ? 2 : 1) || r.inputs[0].txid !== o.commit_txid || r.inputs[0].vout !== 0) throw new Error('The reveal does not spend this commit – nothing signed.');
    if (r.inputs[0].amount !== c.outputs[0].value || r.inputs[0].script !== spk) throw new Error('The reveal input does not match the commit – nothing signed.');
    commitSigned = W.signMeasured(c, k.seg, 'native');
  }
  if (r.outputs.length !== (withParent ? 2 : 1) || r.outputs[0].script !== dest) throw new Error('The reveal does not go to your address – nothing signed.');
  if (withParent) {
    // the parent's coin: on the own SegWit address, back to it with its full value (the fee comes from the commit)
    const pi = r.inputs[1], po = r.outputs[1];
    if (pi.script !== k.segScript || po.script !== k.segScript || po.value !== pi.amount) throw new Error('The parent inscription would not come straight back to you – nothing signed.');
  }
  const rtx = asTx(r);
  const prev = [{ value: r.inputs[0].amount, script: commit.scriptPubKey }, ...(withParent ? [{ value: r.inputs[1].amount, script: T.unhex(k.segScript) }] : [])];
  const msg = T.sighash(rtx, 0, prev, 0, commit.leaf);
  rtx.inputs[0].witness = [T.signSchnorr(msg, k.tap.priv), commit.script, commit.control];
  if (withParent) {
    // P2WPKH (BIP143, SIGHASH_ALL) for the parent's coin
    const sig = C.secp256k1.sign(W._bip143(r, 1, k.seg.h160, r.inputs[1].amount), k.seg.priv, { prehash: false, format: 'der' });
    rtx.inputs[1].witness = [C.concatBytes(sig, Uint8Array.of(1)), k.seg.pubBytes];
  }
  const w = T.weight(rtx);
  if (w > T.MAX_STANDARD_TX_WEIGHT) throw new Error(`The reveal weighs ${w} WU, more than ${T.MAX_STANDARD_TX_WEIGHT} – nothing signed.`);
  return { commit: commitSigned, reveal: { hex: T.hex(T.serialize(rtx)), weight: w, txid: T.txid(rtx) } };
}

// ------------------------------------------------------------------ Eine Inschrift verschicken
/** Inschriften und Runes gehen nur an Native SegWit (Nutzer 2026-12-22), nie an Legacy, P2SH oder Taproot -> Skript */
export function ordTo(c, to) {
  const s = T.scriptOf(c, to);
  if (!/^0014[0-9a-f]{40}$/.test(s)) throw new Error(`Inscriptions and runes go to Native SegWit addresses only (${c.hrp || ''}1q…).`);
  return s;
}

/** Prueft das Angebot der Box (Eingang 0 = der Ausgang der Inschrift, Ziel selbst aus der Adresse gerechnet) und signiert */
export function checkSend(o, k, c, satpoint, to) {
  const tx = o.tx;
  const [stx, svout] = String(satpoint).split(':');
  if (tx.inputs[0]?.txid !== stx || String(tx.inputs[0]?.vout) !== svout) throw new Error('The box spends another output than the inscription\'s – nothing signed.');
  if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  const want = ordTo(c, to);
  if (tx.outputs[0]?.script !== want) throw new Error('Output 0 does not go to the address you typed – nothing signed.');
  if (tx.outputs[0].value !== tx.inputs[0].amount) throw new Error('Output 0 does not carry the whole inscription output – nothing signed.');
  if (tx.outputs.length > 2 || tx.outputs.slice(1).some((x) => x.script !== k.segScript)) throw new Error('The rest does not come back to you – nothing signed.');
  return W.signMeasured(tx, k.seg, 'native');
}

// ------------------------------------------------------------------ LTC-20 / BRC-20
/** "12.5" with `dec` places -> BigInt in 18-place units (as the index gives balances), or throws */
export function units18(s, dec = 18) {
  const t = String(s).trim();
  if (!/^\d+(\.\d+)?$/.test(t)) throw new Error('Amounts are digits with an optional decimal point.');
  const [i, f = ''] = t.split('.');
  if (f.length > dec) throw new Error(`This token has ${dec} decimal places.`);
  if (f.length > 18) throw new Error('At most 18 decimal places.');
  return BigInt(i) * 10n ** 18n + BigInt((f + '0'.repeat(18)).slice(0, 18));
}

/** Betrag mit 18 Stellen (OPI-Form) auf die Stellen des Tickers */
export function amt(raw, dec) {
  const s = String(raw || '0').padStart(19, '0');
  const int = s.slice(0, -18).replace(/^0+(?=\d)/, '');
  const frac = s.slice(-18).slice(0, Number(dec ?? 18)).replace(/0+$/, '');
  return frac ? `${int}.${frac}` : int;
}

/** The inscription text of a token operation (same rules as chaind's index: tag, ticker bytes) */
export function tokenText(chain, op, f) {
  const p = chain === 'btctest' ? 'brc-20' : 'ltc-20';
  const tick = String(f.tick || '').trim();
  const n = new TextEncoder().encode(tick).length;
  if (chain === 'btctest' ? n !== 4 : (n < 4 || n > 5)) throw new Error(chain === 'btctest' ? 'BRC-20 tickers here have 4 bytes (5-byte self-mint and 6-byte tickers are not offered yet).' : 'LTC-20 tickers have 4 or 5 bytes (5 bytes: self-mint).');
  if (tick.includes('\0') || tick.includes('"') || tick.includes('\\')) throw new Error('This ticker cannot be used.');
  const num = (k, v, dec) => { units18(v, dec); return String(v).trim(); };
  const o = { p, op, tick };
  if (op === 'deploy') {
    const dec = f.dec === '' || f.dec == null ? null : Number(f.dec);
    if (dec != null && !(Number.isInteger(dec) && dec >= 0 && dec <= 18)) throw new Error('Decimals: a whole number from 0 to 18.');
    o.max = num('max', f.max, dec ?? 18);
    // LTC-20 with 5 bytes = self-mint (spec 3.4): "self_mint":"true", only the holder of this deploy mints; max "0" = no limit
    const self = p === 'ltc-20' && n === 5;
    if (units18(o.max, dec ?? 18) === 0n && !self) throw new Error('The maximum supply must be above 0.');
    if (f.lim) { o.lim = num('lim', f.lim, dec ?? 18); if (units18(o.lim, dec ?? 18) === 0n) throw new Error('The limit per mint must be above 0.'); }
    if (dec != null) o.dec = String(dec);
    if (self) o.self_mint = 'true';
  } else if (op === 'mint' || op === 'transfer') {
    o.amt = num('amt', f.amt, f.dec ?? 18);
    if (units18(o.amt, f.dec ?? 18) === 0n) throw new Error('The amount must be above 0.');
  } else throw new Error('unknown operation');
  return JSON.stringify(o);
}

// ------------------------------------------------------------------ Runes
/** "12.5" with `div` places -> BigInt in the rune's smallest unit, or throws */
export function runeUnits(s, div) {
  const t = String(s).trim();
  if (!/^\d+(\.\d+)?$/.test(t)) throw new Error('Amounts are digits with an optional decimal point.');
  const [i, f = ''] = t.split('.');
  if (f.length > div) throw new Error(`This rune has ${div} decimal places.`);
  return BigInt(i + f.padEnd(div, '0'));
}

/** Smallest units -> text with `div` places (display only; a JSON number above 2^53 is shown as the index sent it) */
export function fmtRune(v, div) {
  if (v == null) return '?';
  const s = String(v);
  if (!/^\d+$/.test(s)) return s;
  if (!div) return s;
  const p = s.padStart(div + 1, '0');
  const f = p.slice(-div).replace(/0+$/, '');
  return f ? `${p.slice(0, -div)}.${f}` : p.slice(0, -div);
}

const idOf = (s) => { const [b, t] = String(s).split(':'); if (!/^\d+$/.test(b || '') || !/^\d+$/.test(t || '')) throw new Error('rune id'); return { block: BigInt(b), tx: BigInt(t) }; };

/** Mint: checks the box's offer (own inputs, output 0 = own POSTAGE, runestone = mint of this id) and signs */
export function checkMint(o, k, id) {
  const tx = o.tx, outs = tx.outputs;
  if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  const want = T.hex(T.runestone({ mint: idOf(id) }));
  if (outs[outs.length - 1]?.script !== want || outs[outs.length - 1].value !== 0) throw new Error('The runestone of the box is not a mint of this rune – nothing signed.');
  if (outs[0]?.script !== k.segScript || !outs.slice(0, -1).every((x) => x.script === k.segScript)) throw new Error('The minted runes or the change do not stay with you – nothing signed.');
  return W.signMeasured(tx, k.seg, 'native');
}

/** Send: the first `kept` outputs give coins that also carry an inscription straight back to you, each with exactly its value (C2);
 *  the output after them = the typed address, runestone = edict(id, amount -> there) (+ pointer to the own output behind it), rest own.
 *  `held`: outpoints of your inscriptions as this page knows them */
export function checkRuneSend(o, k, c, id, units, to, held = new Set()) {
  const tx = o.tx, outs = tx.outputs, n = Number(o.kept || 0);
  if (!Number.isInteger(n) || n < 0 || n > outs.length - 2) throw new Error('The offer of the box does not add up – nothing signed.');
  if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  for (let i = 0; i < n; i++) if (outs[i].script !== k.segScript || outs[i].value !== tx.inputs[i]?.amount) throw new Error('An inscription would not stay with you – nothing signed.');
  if (tx.inputs.slice(n).some((i) => held.has(`${i.txid}:${i.vout}`))) throw new Error('A coin with an inscription would be spent – nothing signed.');
  if (outs[n]?.script !== ordTo(c, to)) throw new Error('The runes would not go to the address you typed – nothing signed.');
  const { block, tx: t } = idOf(id);
  const want = T.hex(T.runestone({ edicts: [{ block, tx: t, amount: units, output: n }], ...(o.rest ? { pointer: n + 1 } : {}) }));
  if (outs[outs.length - 1]?.script !== want || outs[outs.length - 1].value !== 0) throw new Error('The runestone of the box does not send exactly this amount – nothing signed.');
  if (o.rest && outs[n + 1]?.script !== k.segScript) throw new Error('The rest of your runes would not come back to you – nothing signed.');
  if (!outs.slice(n + 1, -1).every((x) => x.script === k.segScript)) throw new Error('The change does not come back to you – nothing signed.');
  return W.signMeasured(tx, k.seg, 'native');
}

// ------------------------------------------------------------------ Runes anlegen (Commit, 6 Bloecke, Reveal)
/** The form as the box reads it, plus what the page computes itself (spaced name, commitment, runestone) */
export function etchPlan(f) {
  const text = String(f.rune || '').trim().toUpperCase();
  if (!text) throw new Error('Please give a name.');
  const s = T.spacedRune(text);
  if (!/^[A-Z]+$/.test(s.name)) throw new Error('Rune names are letters A–Z (spacers • or . between them).');
  let spaced = '';
  [...s.name].forEach((c, i) => { spaced += c; if (s.spacers & (1 << i)) spaced += '•'; });
  const div = f.divisibility === '' || f.divisibility == null ? 0 : Number(f.divisibility);
  if (!(Number.isInteger(div) && div >= 0 && div <= 38)) throw new Error('Decimals: 0 to 38');
  const sym = String(f.symbol || '').trim();
  if ([...sym].length > 1) throw new Error('The symbol is one character.');
  const u = (v, d) => (String(v || '').trim() ? runeUnits(v, d) : 0n);
  const premine = u(f.premine, div), amount = u(f.amount, div), cap = u(f.cap, 0);
  if ((amount > 0n) !== (cap > 0n)) throw new Error('Open minting needs both: an amount per mint and a number of mints (cap).');
  if (premine === 0n && amount === 0n) throw new Error('Without premine and without open minting there would be nothing of this rune.');
  const etching = { rune: s.rune, spacers: s.spacers, divisibility: div, symbol: sym || undefined, premine, ...(amount > 0n ? { terms: { amount, cap } } : {}) };
  const commitment = T.runeCommitment(s.rune), picture = String(f.picture || '').trim();
  const plan = { spaced, rune: s.rune, picture, stone: T.hex(T.runestone({ etching })) };
  // a picture: i0 has no content type and no body, only the delegate (tag 11) and the commitment (tag 13)
  if (picture) Object.assign(plan, { ct: '', body: new Uint8Array(0), tags: [[11, delegateValue(picture)], [13, commitment]] });
  else Object.assign(plan, { ct: 'text/plain;charset=utf-8', body: new TextEncoder().encode(spaced), tags: [[13, commitment]] });
  return plan;
}

export const PIC_ID = /^[0-9a-f]{64}i\d+$/;

/** ord's InscriptionId::value: the txid in its own byte order (the reverse of the hex), the index little endian without trailing zeros */
export function delegateValue(id) {
  if (!PIC_ID.test(id) || Number(id.slice(65)) > 0xffffffff) throw new Error('Picture: an inscription id is 64 hex characters, i and a number.');
  const txid = T.unhex(id.slice(0, 64)).reverse(), le = [];
  for (let n = Number(id.slice(65)); n > 0; n = Math.floor(n / 256)) le.push(n % 256);
  return Uint8Array.from([...txid, ...le]);
}

/** Commit: own inputs, output 0 = our own commit script for this name, rest own. Reveal: that commit -> own POSTAGE + our runestone */
export function checkEtch(o, k, plan) {
  const commit = T.commitFor(k.tap.priv, plan.ct, plan.body, plan.tags);
  const spk = T.hex(commit.scriptPubKey);
  if (o.commit_script !== spk || o.runestone !== plan.stone || o.rune !== plan.spaced) throw new Error('The box computed another commit or runestone – nothing signed.');
  const tx = o.tx;
  if (o.phase === 'commit') {
    if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
    if (tx.outputs[0]?.script !== spk || tx.outputs.length > 2 || tx.outputs.slice(1).some((x) => x.script !== k.segScript)) throw new Error('The commit pays somewhere else – nothing signed.');
    return W.signMeasured(tx, k.seg, 'native');
  }
  if (tx.inputs.length !== 1 || tx.inputs[0].script !== spk) throw new Error('The reveal does not spend this commit – nothing signed.');
  if (tx.outputs.length !== 2 || tx.outputs[0].script !== k.segScript || tx.outputs[1].script !== plan.stone || tx.outputs[1].value !== 0) throw new Error('The reveal does not pay to you with this runestone – nothing signed.');
  return signReveal(k, commit, tx);
}

/** The reveal as the page signs it: script path of the commit; tx = {version, locktime, inputs: [{txid, vout, sequence, amount}], outputs: [{value, script hex}]} */
export const revealTx = (tx) => ({ version: tx.version, locktime: tx.locktime, inputs: [{ txid: tx.inputs[0].txid, vout: tx.inputs[0].vout, sequence: tx.inputs[0].sequence }], outputs: tx.outputs.map((x) => ({ value: x.value, script: T.unhex(x.script) })) });

export function signReveal(k, commit, tx) {
  const rtx = revealTx(tx);
  const msg = T.sighash(rtx, 0, [{ value: tx.inputs[0].amount, script: commit.scriptPubKey }], 0, commit.leaf);
  rtx.inputs[0].witness = [T.signSchnorr(msg, k.tap.priv), commit.script, commit.control];
  const w = T.weight(rtx);
  if (w > T.MAX_STANDARD_TX_WEIGHT) throw new Error('The reveal is too large – nothing signed.');
  return { hex: T.hex(T.serialize(rtx)), vsize: Math.ceil(w / 4), txid: T.txid(rtx) };
}

// ------------------------------------------------------------------ Coins von Taproot zurueck
/**
 * Checks the box's recovery and signs it by the key path: every input must be exactly our Taproot key tweaked with its
 * leaf (none = the background address) - so a wrong leaf or foreign coins are refused - and the one output our SegWit.
 */
export function checkRecover(o, k) {
  const tx = o.tx, { x } = T.xonly(k.tap.priv);
  if (!tx.inputs.length) throw new Error('Nothing to sign.');
  const roots = tx.inputs.map((i) => {
    const root = i.leaf ? T.unhex(i.leaf) : null;
    if (root && root.length !== 32) throw new Error('A leaf of the box is not 32 bytes – nothing signed.');
    if (`5120${T.hex(T.tweak(x, root).x)}` !== i.script) throw new Error('The box offered coins that are not on your Taproot key – nothing signed.');
    return root;
  });
  if (tx.outputs.length !== 1 || tx.outputs[0].script !== k.segScript) throw new Error('The coins would not come back to your SegWit address – nothing signed.');
  const rtx = { version: tx.version, locktime: tx.locktime, inputs: tx.inputs.map((i) => ({ txid: i.txid, vout: i.vout, sequence: i.sequence })), outputs: tx.outputs.map((y) => ({ value: y.value, script: T.unhex(y.script) })) };
  const prev = tx.inputs.map((i) => ({ value: i.amount, script: T.unhex(i.script) }));
  rtx.inputs.forEach((inp, i) => { inp.witness = [T.signSchnorr(T.sighash(rtx, i, prev, 0, null), T.tweakPriv(k.tap.priv, roots[i]))]; });
  const w = T.weight(rtx);
  return { hex: T.hex(T.serialize(rtx)), vsize: Math.ceil(w / 4), txid: T.txid(rtx) };
}
