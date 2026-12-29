// Dateien, die nicht in eine Transaktion passen (Plan 2026-12-25; seit Paket 6 ein Baustein der Vorhaben, steps.js).
//
// Eine Transaktion teilt die Coins auf, dann je Teil ein Befehl 14 in einem eigenen Block-Gang, zuletzt der Kopf (15), der sie
// zusammenbindet. Dauert es, bis alle Teile im Block stehen, zeigt die Meldung des Vorhabens den Stand. Ab dem Kopf braucht es die Datei
// nicht mehr: der Rest des Vorhabens (Ordner, Eintrag, App) geht dann wie jedes andere in einem Block, auch nach dem Neuladen.
import * as C from './crypto.js?v=18';
import * as W from './wallet.js?v=18';
import * as T from './ordtx.js?v=4';
import * as MB from './moonbrix.js?v=10';
import * as K from './kit.js?v=6';
import * as ST from './steps.js?v=3';

let X = null;
export function setup(x) { X = x; ST.setBig(big, rough); }

const MOST = 100;                                          // Teile je Datei (mbx.rs SPLIT_MOST)
export const fileMax = (net) => ST.PART(net) * MOST;
const num = (n) => n.toLocaleString('en-GB');

// Angefangene grosse Dateien, damit nach einer Unterbrechung nichts doppelt bezahlt wird: nur Kette, Pruefsumme und txids der
// Teile, nie die Datei. Verschluesselt im Browser (kit.js marks, PCD4), die zehn neuesten.
const begun = {
  name: (r) => `${r.net} ${r.sha}`,
  find: (net, sha) => { const r = K.marks.get('file', `${net} ${sha}`); return r && r.part === ST.PART(net) ? r : null; },
  put(rec) {
    rec.at = Date.now();
    K.marks.set('file', begun.name(rec), rec);
    K.marks.all('file').sort((a, b) => b[1].at - a[1].at).slice(10).forEach(([n]) => K.marks.set('file', n, null));
  },
};
K.marks.adopt((id) => {   // bis v147 lagen sie offen da
  const key = `arcade-mbfile:${id}`, old = JSON.parse(localStorage.getItem(key) || '[]');
  old.reverse().forEach(begun.put);
  localStorage.removeItem(key);
});

/** Was ein Teil kostet: {fee, value: so gross muss sein Coin sein} */
function partCost(net, k, bytes, rate, dust) {
  const payload = bytes + 3;
  if (net === 'kot') {
    // 6 OP_RETURN, ebenso viele eigene Ausgaben (Relay-Regel, mbx.rs), Wechselgeld
    const fee = Math.ceil((160 + payload + 6 * 15 + 7 * 34) * rate) + 10;
    return { fee, value: fee + 7 * dust };
  }
  const script = MB.envelope(T.xonly(k.tap.priv).x, new Uint8Array(payload)).length;
  const fee = Math.ceil((153 + (330 + 110 + script) / 4 + 2) * rate) + 2;
  return { fee, value: fee + 2 * dust };
}
function checkSplit(tx, own) {
  if (tx.inputs.some((i) => i.script !== own) || tx.outputs.some((x) => x.script !== own)) throw new Error('The offer moves coins somewhere else than to yourself – nothing signed.');
}

/** Eine Aufteilung der Coins senden oder auf sie warten; fertig, wenn `n` Coins zu `value` bestaetigt sind. -> was sie kostete */
async function coinsFor({ net, by, k, fee, same, tell, line, group }, rec, n, value) {
  let again = !!rec.split, spent = 0;   // gleich nach dem Block kennt der Index die neuen Coins noch nicht: erst noch einmal fragen
  for (let turn = 0; turn < 480; turn++) {
    let o, hex, sum = 0;
    same();
    if (net === 'kot') {
      for (let i = 0; i < 5; i++) {
        o = await X.api('/api/mbsplit', { n, value, old: rec.split, fee: sum });
        if (!o.tx) break;
        checkSplit(o.tx, k.script);
        hex = C.signTx(o.tx, by);
        const want = Math.ceil((hex.length / 2) * fee.rate) + 1;
        if (sum >= want) break;
        sum = want;
      }
    } else {
      o = await X.api('/api/ord/mbsplit', { chain: net, address: k.addr, n, value, old: rec.split, rate: fee.rate });
      if (o.tx) { checkSplit(o.tx, k.script); hex = W.signMeasured(o.tx, k.seg, 'native').hex; }
    }
    if (o.ready) return spent;
    if (o.tx && again) again = false;
    else if (o.tx) {
      again = true;
      const r = await K.sendTx(net === 'kot' ? '/api/chainsend' : '/api/ord/send', { chain: net, offer: o.offer, hex }, { chain: net, note: tell, log: line && { n: 0, ...line, fee: o.tx.fee, group, sum: true } });
      spent += o.tx.fee; rec.split = r.txid; begun.put(rec);
    }
    tell(`step 1 of 3: your coins are being split into ${n} pieces, waiting for the ${K.nextBlock(net)}`);
    await ST.idle(15);
  }
  throw new Error('The coins are still not in a block after two hours.');
}
async function sendPart({ net, box, by, fee, same, line, group }, data) {
  for (let t = 0; ; t++) {
    same();
    try {
      const r = await ST.run(net, box, [{ cmd: { cmd: 'part', data } }], { what: 'Part', ask: false, quiet: true, part: true, by, fee, log: line, group });
      if (!r) throw new Error('The page is locked.');
      return r.id;
    } catch (e) {   // ein Commit fuer genau diesen Teil steht noch im Mempool (Unterbrechung zwischen Commit und Reveal)
      if (t > 60 || !/waits for its block/.test(e.message)) throw e;
      await ST.idle(30);
    }
  }
}

const cuts = new WeakMap();   // Datei -> {P, parts, hashes}: das Formular fragt nach jeder Aenderung
/** Was von einer Datei schon auf der Kette ist */
async function look(net, k, f) {
  const P = ST.PART(net), n = Math.ceil(f.data.length / P);
  if (n > MOST) throw new Error(`${f.name}: ${num(f.data.length)} bytes – at most ${num(fileMax(net))} are possible.`);
  if (cuts.get(f.data)?.P !== P) { const l = Array.from({ length: n }, (_, i) => f.data.subarray(i * P, (i + 1) * P)); cuts.set(f.data, { P, parts: l, hashes: l.map(ST.shaOf) }); }
  const sha = ST.shaOf(f.data), { parts, hashes } = cuts.get(f.data);
  const rec = begun.find(net, sha) || { net, sha, part: P, split: '', parts: Array(n).fill(null) };
  /** Welche Teile stehen schon in einem Block: derselbe Inhalt, vom selben Absender (sonst gilt der Kopf nicht) */
  const there = async () => {
    const at = rec.parts.map((t, i) => [t, i]).filter(([t]) => t), ok = Array(n).fill(false);
    const l = at.length ? await ST.mb(net, 'mb_parts', [at.map(([t]) => t)]) : [];
    at.forEach(([, i], j) => { ok[i] = !!l[j] && l[j].sha === hashes[i] && l[j].sender === k.addr; });
    return ok;
  };
  return { f, sha, n, parts, rec, there, open: () => rec.parts.filter((t) => !t).length };
}
/** Alle Teile einer Datei in den Block bringen -> was es kostete */
async function upload(run, x, one) {
  const { net, same, tell } = run, { rec, n, parts, there } = x, name = x.f.name;
  const say = (t) => tell(run.many ? `${name}: ${t}` : t), go = { ...run, tell: say };
  let ok = await there(), spent = 0;
  begun.put(rec);
  for (let round = 0; !ok.every(Boolean); round++) {
    if (round > 5) throw new Error('Some parts do not get into a block.');
    // gesendete, die weder im Mempool noch in einem gelesenen Block stehen, noch einmal
    const sent = rec.parts.filter((t, i) => t && !ok[i]);
    if (sent.length) {
      const { gone } = await X.api(net === 'kot' ? '/api/mbsplit' : '/api/ord/mbsplit', { chain: net, sent });
      if (gone.length) {
        for (let t = 0; t < 40; t++) { const st = await ST.mb(net, 'mb_status'); if (st.tip != null && st.height >= st.tip) break; await ST.idle(15); }
        ok = await there();
        rec.parts = rec.parts.map((t, i) => (gone.includes(t) && !ok[i] ? null : t));
      }
    }
    const need = rec.parts.map((t, i) => (t ? -1 : i)).filter((i) => i >= 0);
    if (need.length) {
      spent += await coinsFor(go, rec, need.length, one.value);
      for (const [j, i] of need.entries()) {
        same();
        say(`step 2 of 3: sending part ${j + 1} of ${need.length}`);
        rec.parts[i] = await sendPart(run, parts[i]);
        spent += one.fee;
        begun.put(rec);
      }
    }
    for (let t = 0; t < 120; t++) {
      ok = await there();
      if (ok.every(Boolean)) break;
      say(`step 2 of 3: ${ok.filter(Boolean).length} of ${n} parts are in a block`);
      await ST.idle(15);
      same();
    }
  }
  return spent;
}

/** Welche grossen Dateien noch fehlen und was alles zusammen etwa kostet: price() rechnet mit der Gebuehr, die gerade gilt -> {one: ein Teil, sum} */
async function survey(net, steps, { by, k, fee }) {
  const isBig = (s) => s.cmd?.cmd === 'inscribe' && s.cmd.data.length > ST.PART(net);
  if (net === 'kot' && by.n) throw new Error('Large files are sent from Account 1.');
  await K.feeFor(net, fee);
  const { dust } = await X.api(`/api/dust?chain=${net}&address=${encodeURIComponent(k.addr)}`), files = [];
  if (!Number.isFinite(dust)) throw new Error('The dust limit of the chain is not readable.');
  for (const s of steps.filter(isBig)) if (!await ST.paid.find(net, s.cmd)) files.push({ s, ...await look(net, k, s.cmd) });
  const price = () => {
    const one = partCost(net, k, ST.PART(net), fee.rate, dust);
    return { one, sum: files.reduce((a, x) => a + x.open() * one.fee + Math.ceil((500 + 34 * x.open() + 32 * x.n) * fee.rate), 0) + steps.filter((s) => !isBig(s)).reduce((a, s) => a + ST.atMost(net, s, fee.rate), 0) };
  };
  return { files, dust, price };
}
/** Fuer die Gebuehrenzeile eines Formulars (steps.js roughly) */
async function rough(net, steps, o) {
  const by = o.by || X.acct(), v = await survey(net, steps, { by, k: ST.keysOf(net, by), fee: o.fee });
  return v.files.length ? { fee: v.price().sum, parts: v.files.reduce((a, x) => a + x.n, 0) } : null;   // null: es ist alles schon da, der Rest laesst sich bauen
}
/** Ein Vorhaben mit einer oder mehreren grossen Dateien (von steps.js run gerufen, `o` wie dort): eine Karte, dann die Teile, dann der Rest. Nach der Karte laeuft es im
 *  Hintergrund (steps.js tick ruft es mit `auto` wieder), wie nach einem Neuladen: das Formular ist frei, und den Stand zeigt die Meldung */
async function big(net, box, steps, o, say) {
  const { by, fee, what } = o, k = ST.keysOf(net, by), title = ST.titleOf(what), same = ST.sameOwner(title), lines = typeof o.lines === 'function' ? o.lines(null) : o.lines || [];
  say('Looking what is on the chain already …');
  const { files, dust, price: now } = await survey(net, steps, { by, k, fee });
  say('', 'muted');
  if (!files.length) return ST.run(net, box, steps, { ...o, parts: true });   // alles schon da: es fehlt nur der Rest
  const id = o.rec || `steps ${net} ${files[0].sha.slice(0, 20)}`;
  if (!o.auto && ST.long.on(id)) throw new Error(`${files[0].f.name} is on its way already. The notices at the top show how far it is.`);
  const parts = files.reduce((a, x) => a + x.n, 0), open = files.reduce((a, x) => a + x.open(), 0), all = (n) => ST.coins(net, n);
  let one, sum;
  const price = () => { ({ one, sum } = now()); };
  price();
  if (o.auto && sum > o.most && o.was < fee.rate) { fee.rate = o.was; price(); }   // so teuer war es bestaetigt
  if (o.auto && sum > o.most) return { dear: sum };
  while (o.ask !== false && !(o.most >= sum)) {
    const ok = await K.askFee(fee, (x) => X.confirmCard(box, what, [...lines, ...X.accountRow(by),
      ['How', `${files.map((f) => f.f.name).join(', ')} in ${parts} parts, each its own transaction, then one that ties them together: at least 4 blocks`],
      ...(open < parts ? [['Continues', `${parts - open} of ${parts} parts were sent before and are not paid again`]] : []),
      ...(net === 'kot' ? [] : [['Chain', ST.nameOf(net)]]), ['Fee', `about ${all(sum)} for everything`]],
    open < parts ? 'Continue' : 'Send all', { chain: net, fee: x, warn: typeof o.warn === 'function' ? '' : o.warn, details: [['Size', `${num(files.reduce((a, x) => a + x.f.data.length, 0))} bytes at ${fee.rate} sat/${net === 'kot' ? 'byte' : 'vByte'}`], ...(net === 'kot' ? [] : [['Stays yours', `${all(dust * (open + 1))} on your own address`]])] }));
    if (!ok) { say('Cancelled. Nothing was sent.', 'muted'); return null; }
    price();
    if (ok === true) break;
  }
  same();
  const group = o.group || `file ${net} ${files[0].sha}`, last = steps.at(-1);
  const line = o.log === false ? false : MB.entry(last.cmd || { cmd: 'inscribe' }, what, lines, o.log);
  if (!o.auto) {
    await ST.long.open(id, { net, by, what, line, lines, fee, most: Math.max(o.most || 0, sum), group, ids: o.ids }, steps, false);
    setTimeout(ST.tick, 300);
    return { later: true, id, parts: open || parts };
  }
  const end = K.begin(title);
  const run = { net, box, by, k, fee, same, line, group, many: files.length > 1, tell: (t) => { say(`${t} …`); end.say(`${title}: ${t}`); ST.long.say(id, t); } };
  let most = Math.max(o.most || 0, sum), todo = steps;
  await ST.long.open(id, { net, by, what, line, lines, fee, most, group, ids: o.ids }, steps);
  try {
    await ST.idle(0);   // erst, wenn gerade nichts anderes baut
    for (const x of files) {
      most -= await upload(run, x, one);
      const { data: _, ...f } = x.s.cmd;
      todo = todo.map((s) => (s === x.s ? { ...s, cmd: { cmd: 'meta', head: { mime: f.mime, name: f.name, sha: C.hexToBytes(x.sha) }, parts: x.rec.parts } } : s));
      await ST.long.steps(id, todo, most);
    }
    run.tell('step 3 of 3: tying the parts together');
    return await ST.run(net, box, todo, { ...o, what, lines, by, fee, group, rec: id, most, parts: true, ready: null });
  } catch (e) {
    throw e.moved ? ST.halted(title, 'Nothing is lost: open that wallet again, and it goes on.') : Object.assign(new Error(`${e.message} Nothing is lost: what is on the chain is not paid again.`), { finish: id });
  } finally { end(); ST.long.rest(id); }
}
