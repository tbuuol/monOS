// Schreibt das Haupt-Script der Karten-Packs EINMAL ein (Nutzer 2026-12-31): Brotli (Tag 9), an die Adresse des Signierdienstes.
// Prueft vorher die Pruefsumme der freigegebenen Datei. Ohne --send wird nur gebaut und gezeigt.
//
//   node inscribe-parent.mjs --chain ltctest --file engine.js --to <Adresse von packsign> --rate 2 [--send] < Datei mit 12 Woertern
//
// Gezahlt wird aus der Native-SegWit-Adresse von Account 1 dieser Woerter. Der Commit wird vor dem Reveal als Datei abgelegt
// (parent-<Kette>.json, ohne Schluessel): bricht es dazwischen ab, sendet --again genau dieselben beiden noch einmal.
import fs from 'node:fs';
import zlib from 'node:zlib';
import { createHash } from 'node:crypto';
import * as W from '../../admin/web/arcade/wallet.js';
import * as T from '../../admin/web/arcade/ordtx.js';

const APPROVED = '0d94a5d7e57559231bfd6f5b1cae480be7b34d0bb340635d51203466127c7dc7', POSTAGE = 10000;
const NETS = { ltctest: { port: 19334, c: { chain: 'ltctest', testnet: true, segwit: true, hrp: 'tltc' } }, ltc: { port: 9334, c: { chain: 'ltc', segwit: true, hrp: 'ltc' } } };
const arg = (k) => { const i = process.argv.indexOf(`--${k}`); return i < 0 ? '' : process.argv[i + 1] || ''; }, has = (k) => process.argv.includes(`--${k}`);
const die = (t) => { console.error(t); process.exit(1); };
const net = NETS[arg('chain')] || die('--chain ltctest|ltc'), { c } = net, out = `parent-${c.chain}.json`;
const rpc = async (method, params = []) => {
  const r = await (await fetch(`http://127.0.0.1:${net.port}/`, { method: 'POST', body: JSON.stringify({ id: 1, method, params }) })).json();
  if (r.error) throw new Error(`${method}: ${r.error.message}`);
  return r.result;
};
const push = async (j) => { for (const [k, h] of [['commit', j.commit], ['reveal', j.reveal]]) { await rpc('sendrawtransaction', [h]).catch((e) => { if (!/already|known/i.test(e.message)) throw e; }); console.log(`${k} gesendet`); } console.log(`Haupt-Script: ${j.id}`); };
if (has('again')) { await push(JSON.parse(fs.readFileSync(out))); process.exit(0); }
if (fs.existsSync(out)) die(`${out} gibt es schon: das Haupt-Script wurde hier schon einmal gebaut (--again sendet es noch einmal)`);

const file = fs.readFileSync(arg('file')), sha = createHash('sha256').update(file).digest('hex');
if (sha !== APPROVED) die(`Das ist nicht die freigegebene Datei: ${sha}`);
const body = zlib.brotliCompressSync(file, { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11, [zlib.constants.BROTLI_PARAM_LGWIN]: 24, [zlib.constants.BROTLI_PARAM_MODE]: zlib.constants.BROTLI_MODE_TEXT, [zlib.constants.BROTLI_PARAM_SIZE_HINT]: file.length } });
if (!zlib.brotliDecompressSync(body).equals(file)) die('Brotli');
const words = fs.readFileSync(0, 'utf8').match(/(?:\b[a-z]{3,8}\b[ \t]+){11}\b[a-z]{3,8}\b/) || die('keine 12 Woerter auf stdin');
const a = { words: words[0].trim().replace(/\s+/g, ' '), n: 0 }, seg = W.keyFor(a, c, 'native'), tap = W.keyFor(a, c, 'taproot'), from = W.addressOf(c, 'native', seg), own = `0014${T.hex(seg.h160)}`;
const to = T.scriptOf(c, arg('to')), rate = Number(arg('rate'));
if (!/^0014[0-9a-f]{40}$/.test(to) || !(rate >= 1 && rate <= 500)) die('--to (Native SegWit) und --rate 1..500');

const commit = T.commitFor(tap.priv, 'text/javascript;charset=utf-8', new Uint8Array(body), [[9, new TextEncoder().encode('br')]]), spk = T.hex(commit.scriptPubKey);
const revealFee = Math.ceil(T.revealWeight(commit) / 4 * rate), value = POSTAGE + revealFee;
const outs = (await rpc('ord_outputs_address', [from, 'any', null])).outputs.filter((o) => !o.spent && o.confirmations > 0 && o.indexed && !o.inscriptions?.length && !Object.keys(o.runes || {}).length).sort((x, y) => y.value - x.value);
let tx = null, signed = null;
for (let n = 1; n <= outs.length && !tx; n++) {
  const l = outs.slice(0, n), sum = l.reduce((s, o) => s + o.value, 0), fee = Math.ceil((11 + 68 * n + 43 + 31) * rate), change = sum - value - fee;
  if (change < 1000) continue;
  tx = { version: 2, locktime: 0, inputs: l.map((o) => ({ txid: o.outpoint.split(':')[0], vout: Number(o.outpoint.split(':')[1]), amount: o.value, script: own, sequence: 0xfffffffd })), outputs: [{ value, script: spk }, { value: change, script: own }] };
  signed = W.signMeasured(tx, seg, 'native');
  console.log(`Commit: ${n} Eingaenge, ${signed.vsize} vB, Gebuehr ${fee}, Wechselgeld ${change}`);
}
if (!tx) die(`Nicht genug bestaetigte Coins auf ${from} (${value} noetig)`);
const ctxid = T.txid({ version: 2, locktime: 0, inputs: tx.inputs, outputs: tx.outputs.map((o) => ({ value: o.value, script: T.unhex(o.script) })) });
const r = T.reveal(tap.priv, commit, { txid: ctxid, vout: 0 }, value, T.unhex(to), revealFee, POSTAGE), id = `${r.txid}i0`;
console.log(`Datei ${file.length} Bytes, Brotli ${body.length}, Reveal ${Math.ceil(r.weight / 4)} vB, Gebuehr ${revealFee}\nvon ${from}\nan ${arg('to')}\nHaupt-Script wird ${id}`);
if (r.weight > T.MAX_STANDARD_TX_WEIGHT) die('zu gross');
if (!has('send')) process.exit(0);
const j = { id, commit: signed.hex, reveal: r.raw };
fs.writeFileSync(out, JSON.stringify(j), { flag: 'wx' });
await push(j);
