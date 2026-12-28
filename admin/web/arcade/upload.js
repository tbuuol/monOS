// App hochladen (Plan MoonBrix S4, Nutzer 2026-12-19 G1/H1/H2): wer eine App erstellt, waehlt die Kette – Kotia
// (OP_RETURN, bis 15.000 Bytes je Ausgabe, 6 je Transaktion), Litecoin Testnet oder Bitcoin Testnet (Taproot-Umschlag,
// Commit + Reveal wie eine Inschrift). Erst die Dateien (Befehl 13: Spielseite, Cover, Icon), je in einem eigenen Block,
// dann die App selbst (Befehl 27) auf einer eigenen IP derselben Kette. Die App gehoert der IP; gleicher Name auf
// derselben IP = neue Version, die alte verschwindet (keine alten Versionen).
//
// Grosse Dateien (Plan 2026-12-25, Paket 5): putFile teilt sie auf - eine Transaktion teilt die Coins auf, dann je Teil ein
// Befehl 14, zuletzt der Kopf (15). Senden ueber das Mesh fuer Ketten ohne eigenen Knoten (hier laufen alle drei selbst).
import * as C from './crypto.js?v=17';
import * as W from './wallet.js?v=17';
import * as T from './ordtx.js?v=3';
import * as D from './ord.js?v=22';
import * as MB from './moonbrix.js?v=7';
import * as K from './kit.js?v=3';

let X = null;
export function setup(ctx) { X = ctx; }

export const CHAINS = [['kot', 'Kotia'], ['ltctest', 'Litecoin Testnet'], ['btctest', 'Bitcoin Testnet'], ['ltc', 'Litecoin'], ['btc', 'Bitcoin']];

const cpOf = (net) => (X.chainParams()?.chains || []).find((c) => c.chain === net) || null;
/** Absender auf der Kette: Kotia = der Account selbst, sonst seine Native-SegWit-Adresse (wie Ordinals). Ohne `by` immer Account 1:
 *  Dateien, Apps und TLDs gehoeren zum Namen (Website-Plan Paket 4) */
function keysOf(net, by = X.acct()) {
  if (net === 'kot') return { addr: by.address };
  const c = cpOf(net);
  if (!c) throw new Error(`${net}: no chain parameters`);
  const seg = W.keyFor(by, c, 'native'), tap = W.keyFor(by, c, 'taproot');
  return { c, seg, tap, addr: W.addressOf(c, 'native', seg), segAddr: W.addressOf(c, 'native', seg), segScript: `0014${C.bytesToHex(seg.h160)}` };
}

/** Die Absender-Adresse auf `net` (Kotia: der Account, sonst seine Native-SegWit-Adresse) */
export function senderOn(net, by) { return keysOf(net, by).addr; }

/** Wer angefangen hat, macht auch weiter (D25): ist inzwischen ein anderes Wallet in diesem Tab offen oder ist er gesperrt, haelt
 *  der Vorgang an. Ein anderer Account desselben Wallets stoert nicht. -> Funktion, die dann wirft */
function sameOwner(what) {
  const who = X.acct()?.login.pubkey;
  return () => { if (!who || X.acct()?.login.pubkey !== who) throw halted(what); };
}
/** Der Satz dazu nennt `what`, denn er erscheint im anderen Wallet */
const halted = (what, how = 'What is already on the chain stays there.') => Object.assign(new Error(`“${what}” stopped: ${X.acct() ? 'another wallet was opened' : 'the page was locked'}. ${how}`), { moved: true });
const nameOf = (net) => (net === 'kot' ? 'Kotia' : cpOf(net)?.name || net), unitOf = (net) => (net === 'kot' ? 'KOT' : cpOf(net)?.unit || net);
const coins = (net, v) => `${K.fmt((v / 1e8).toFixed(8))} ${unitOf(net)}`;
/** Der Commit zu einem MoonBrix-Umschlag (derselbe Leaf wie chaind mb_outputs: <x> OP_CHECKSIG OP_FALSE OP_IF "MB" ...) */
function mbCommit(priv, payload) {
  const { x } = T.xonly(priv);
  const script = MB.envelope(x, payload);
  const leaf = T.tapLeaf(script);
  const q = T.tweak(x, leaf);
  return { script, leaf, program: q.x, control: C.concatBytes(Uint8Array.of(0xc0 | q.parity), x), scriptPubKey: C.concatBytes(Uint8Array.of(0x51, 0x20), q.x) };
}

/** Einen MoonBrix-Befehl auf `net` senden -> txid des Befehls (auf Taproot: des Reveals) oder null (abgebrochen).
 *  `opts.pay`: [{to, value}] Zahlungen in derselben Transaktion (TLD-Claim), nur ueber OP_RETURN (Nutzer 2026-12-20). Sonst
 *  geht nichts an andere: wen der Befehl meint, steht in ihm selbst (Feld `to`, Nutzer 2026-12-25).
 *  `opts.parent`: eigene unbestaetigte Transaktion, deren Wechselgeld diese ausgibt (steht im Block danach; Name-Claim wie
 *  auf Kotia); `opts.ask === false`: der Nutzer hat diesen Schritt schon mit dem vorigen bestaetigt. `opts.fee`: siehe kit.js feeFor.
 *  `opts.by`: welcher Account sendet (sonst Account 1); `opts.log`: die Zeile in der Activity (moonbrix.js entry), false: keine */
export async function sendCmd(net, box, cmd, what, lines, opts = {}) {
  const pay = opts.pay || [], parent = opts.parent || '', ask = opts.ask !== false, fee = opts.fee || {}, by = opts.by || X.acct();
  if (net === 'kot') { const r = await X.mbSend(box, cmd, { what, lines, pay, parent, ask, fee, warn: opts.warn, by, log: opts.log }); return r && r.txid; }
  await K.feeFor(net, fee);
  const k = keysOf(net, by), from = X.accountRow?.(by) || [];
  if (cmd.to && cmd.to === k.segScript) throw new Error('This is your own address.');
  const payload = MB.encode(cmd), coin = (v) => coins(net, v);
  const line = MB.entry(cmd, what, lines, opts.log), sats = pay.reduce((a, p) => a + p.value, 0);
  const put = (offer, hex, o) => K.sendTx('/api/ord/send', { chain: net, offer, hex }, { chain: net, note: (t) => X.msg(box, t, 'wait'), log: line && { n: by.n, ...(sats ? { sats } : {}), ...o, ...line } });
  for (;;) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
    const o = await X.api('/api/ord/mb', { chain: net, address: k.segAddr, x: C.bytesToHex(T.xonly(k.tap.priv).x), payload: MB.hex(payload), rate: fee.rate,
      ...(pay.length ? { pay } : {}), ...(parent ? { parent } : {}) });
    let rows, go;
    if (o.via === 'opreturn') {
      const tx = o.tx, ret = tx.outputs.filter((x) => x.script.startsWith('6a')), own = k.segScript;
      if (tx.inputs.some((i) => i.script !== own)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
      if (ret.some((x) => x.value !== 0) || !MB.carries(ret.map((x) => x.script), payload)) throw new Error('The offer does not carry exactly your command – nothing signed.');
      // ausser OP_RETURN und Wechselgeld genau: jede Zahlung mit ihrem Betrag (wie mbCheck auf Kotia);
      // eine Zahlung an die eigene Adresse ist von Wechselgeld nicht zu trennen -> die eigenen Ausgaben tragen sie mit
      const sc = (a) => T.scriptOf(cpOf(net), a);
      const toSelf = pay.filter((p) => sc(p.to) === own).reduce((a, p) => a + p.value, 0);
      if (toSelf && tx.outputs.filter((x) => x.script === own).reduce((a, x) => a + x.value, 0) < toSelf) throw new Error('The offer does not pay the fee to your own address – nothing signed.');
      const want = pay.filter((p) => sc(p.to) !== own).map((p) => [sc(p.to), p.value]);
      const rest = tx.outputs.filter((x) => !x.script.startsWith('6a') && x.script !== own);
      if (rest.length !== want.length || rest.some((x, i) => x.script !== want[i][0] || x.value !== want[i][1])) throw new Error('The offer pays someone else – nothing signed.');
      const s = W.signMeasured(tx, k.seg, 'native');
      rows = [['Fee', coin(tx.fee)]];
      go = () => put(o.offer, s.hex, { fee: tx.fee });
    } else {
      if (pay.length || parent) throw new Error('This command is too large for an OP_RETURN here – shorten it (e.g. the message).');
      const s = D.checkAndSignCommit(o, k, mbCommit(k.tap.priv, payload));
      rows = [['Fee', `${coin((o.commit ? o.commit.fee : 0) + o.reveal.fee)} for two transactions`], ['Output', `${coin(o.postage)} stay yours`]];
      const both = { group: `mb ${o.commit_txid}`, sum: true };   // zwei Transaktionen, eine Zeile
      go = async () => {
        if (o.phase === 'commit') await put(o.commit_offer, s.commit.hex, { ...both, fee: o.commit.fee });
        try { return await put(o.reveal_offer, s.reveal.hex, { ...both, fee: o.reveal.fee }); } catch (err) {
          throw Object.assign(new Error(`${err.moved ? K.MOVED : err.message} The first of two transactions is out. Do the same again: then only the second one is sent.`), { unsure: err.unsure, txid: err.txid, moved: err.moved });
        }
      };
    }
    const ok = !ask || await K.askFee(fee, (f) => X.confirmCard(box, what, [...lines, ...from, ['Chain', nameOf(net)], ...rows], 'Sign and send', { chain: net, warn: opts.warn, fee: f }));
    if (!ok) return null;
    if (ok !== 'again') return (await go()).txid;
  }
}

/** Hat MoonBrix diesen Befehl abgelehnt? -> Funktion, die in den neuen Bloecken nachsieht: der Grund oder '' */
export function refusal(net, txid) {
  let seen = null;
  return async () => {
    const { height } = await mb(net, 'mb_status', []);
    if (seen === null) seen = height - 1;
    while (seen < height) {
      const ev = (await mb(net, 'mb_events', [seen + 1])).find((x) => x.txid === txid);
      seen += 1;
      if (ev && !ev.ok) return ev.why || 'refused';
    }
    return '';
  };
}
/** Warten, bis MoonBrix den Befehl gelesen hat (die naechste Transaktion braucht bestaetigte Coins) */
async function waitFor(net, box, label, check, txid) {
  const same = sameOwner(label), refused = refusal(net, txid), end = K.begin(`${label}: waiting for its block`);
  try {
    for (let n = 0; n < 240; n++) {
      same();
      if (await check().catch(() => false)) return;
      const why = await refused().catch(() => '');
      if (why) throw new Error(`${label} was refused by MoonBrix: ${why}.`);   // sonst wartete die Seite eine Stunde (D8)
      X.msg(box, `${label}: waiting for the next block … (${Math.floor((n * 15) / 60)} min)`, 'wait');
      await sleep(15);
    }
  } finally { end(); }
  throw new Error(`${label} is still not in a block after an hour – try again later; the files already sent stay valid.`);
}
const mb = (net, method, params) => X.api('/api/mb', { method, params, net }).then((r) => r.result);

// ------------------------------------------------------------------ Dateien, auch grosse
const PART = (net) => (net === 'kot' ? 89000 : 99000);   // so viele Bytes traegt eine Transaktion (6 x 15.000 bzw. moonbrix_tx_max)
const MOST = 100;                                          // Teile je Datei (mbx.rs SPLIT_MOST)
export const fileMax = (net) => PART(net) * MOST;
const num = (n) => n.toLocaleString('en-GB');
const sleep = (s) => new Promise((r) => { setTimeout(r, s * 1000); });
const shaOf = (d) => C.bytesToHex(C.sha256(d));

// Angefangene grosse Dateien, damit nach einer Unterbrechung nichts doppelt bezahlt wird: nur Kette, Pruefsumme und txids der
// Teile, nie die Datei. Verschluesselt im Browser (kit.js marks, PCD4), die zehn neuesten.
const begun = {
  name: (r) => `${r.net} ${r.sha}`,
  find: (net, sha) => { const r = K.marks.get('file', `${net} ${sha}`); return r && r.part === PART(net) ? r : null; },
  put(rec) {
    rec.at = Date.now();
    K.marks.set('file', begun.name(rec), rec);
    K.marks.all('file').sort((a, b) => b[1].at - a[1].at).slice(10).forEach(([n]) => K.marks.set('file', n, null));
  },
  drop: (rec) => K.marks.set('file', begun.name(rec), null),
};
K.marks.adopt((id) => {   // bis v147 lagen sie offen da
  const key = `arcade-mbfile:${id}`, old = JSON.parse(localStorage.getItem(key) || '[]');
  old.reverse().forEach(begun.put);
  localStorage.removeItem(key);
});
let jobs = 0;   // laufende Uebertragungen: ihre Meldungen stehen in einem Kasten, den solange niemand neu zeichnen darf
export const working = () => jobs > 0;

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

/** Eine Aufteilung der Coins senden oder auf sie warten; fertig, wenn `n` Coins zu `value` bestaetigt sind */
async function coinsFor(net, box, k, rec, n, value, rate, same, tell, log) {
  let again = !!rec.split;   // gleich nach dem Block kennt der Index die neuen Coins noch nicht: erst noch einmal fragen
  for (let turn = 0; turn < 480; turn++) {
    let o, hex, fee = 0;
    same();
    if (net === 'kot') {
      const own = `76a914${C.bytesToHex(C.hash160(C.hexToBytes(X.acct().pub)))}88ac`;
      for (let i = 0; i < 5; i++) {
        o = await X.api('/api/mbsplit', { n, value, old: rec.split, fee });
        if (!o.tx) break;
        checkSplit(o.tx, own);
        hex = C.signTx(o.tx, X.acct());
        const want = Math.ceil((hex.length / 2) * rate) + 1;
        if (fee >= want) break;
        fee = want;
      }
    } else {
      o = await X.api('/api/ord/mbsplit', { chain: net, address: k.segAddr, n, value, old: rec.split, rate });
      if (o.tx) { checkSplit(o.tx, k.segScript); hex = W.signMeasured(o.tx, k.seg, 'native').hex; }
    }
    if (o.ready) return;
    if (o.tx && again) again = false;
    else if (o.tx) {
      again = true;
      const r = await K.sendTx(net === 'kot' ? '/api/chainsend' : '/api/ord/send', { chain: net, offer: o.offer, hex }, { chain: net, note: tell, log: log && { n: 0, fee: o.tx.fee, ...log } });
      rec.split = r.txid; begun.put(rec);
    }
    tell(`Step 1 of 3: your coins are being split into ${n} pieces, waiting for the next block … (${Math.floor(turn / 4)} min)`);
    await sleep(15);
  }
  throw new Error('The coins are still not in a block after two hours.');
}
function checkSplit(tx, own) {
  if (tx.inputs.some((i) => i.script !== own) || tx.outputs.some((x) => x.script !== own)) throw new Error('The offer moves coins somewhere else than to yourself – nothing signed.');
}

/** Eine Datei einschreiben -> ihre id (txid) oder null (abgebrochen). Passt sie in eine Transaktion, ist es genau eine. `log`: die Zeile
 *  in der Activity, wenn sie zu etwas Groesserem gehoert (Veroeffentlichen) */
export async function putFile(net, box, f, what, fee = {}, log = null) {
  jobs += 1;
  try { return await put(net, box, f, what, fee, log); } finally { jobs -= 1; }
}
async function put(net, box, f, what, fee, log) {
  const P = PART(net), n = Math.ceil(f.data.length / P);
  if (!f.data.length) throw new Error(`${f.name} is empty.`);
  if (n > MOST) throw new Error(`${f.name}: ${num(f.data.length)} bytes – at most ${num(fileMax(net))} are possible.`);
  if (n === 1) return sendCmd(net, box, { cmd: 'inscribe', mime: f.mime, name: f.name, data: f.data }, what, [['File', `${f.name} (${f.mime}, ${num(f.data.length)} bytes)`]], { fee, log });
  const same = sameOwner(f.name), k = keysOf(net), sha = shaOf(f.data), parts = Array.from({ length: n }, (_, i) => f.data.subarray(i * P, (i + 1) * P)), hashes = parts.map(shaOf);
  const line = log ?? { kind: 'app', group: `file ${net} ${sha}`, text: `Inscribe ${f.name}`, sum: true };   // alle Teile in einer Zeile
  const old = begun.find(net, sha), rec = old || { net, sha, part: P, split: '', parts: Array(n).fill(null) };
  /** Welche Teile stehen schon in einem Block: derselbe Inhalt, vom selben Absender (sonst gilt der Kopf nicht) */
  const there = async () => {
    const at = rec.parts.map((t, i) => [t, i]).filter(([t]) => t), ok = Array(n).fill(false);
    const l = at.length ? await mb(net, 'mb_parts', [at.map(([t]) => t)]) : [];
    at.forEach(([, i], j) => { ok[i] = !!l[j] && l[j].sha === hashes[i] && l[j].sender === k.addr; });
    return ok;
  };
  await K.feeFor(net, fee);
  const d = await X.api(`/api/dust?chain=${net}&address=${encodeURIComponent(k.addr)}`);
  if (!Number.isFinite(d.dust)) throw new Error('The dust limit of the chain is not readable.');
  let ok = await there();
  const open = rec.parts.filter((t) => !t).length;
  let cost, ask;
  do {
    cost = partCost(net, k, P, fee.rate, d.dust);
    const all = open * cost.fee + Math.ceil((200 + 34 * open + 300 + 32 * n) * fee.rate);
    ask = await K.askFee(fee, (x) => X.confirmCard(box, what, [['File', `${f.name} (${f.mime}, ${num(f.data.length)} bytes)`],
      ['How', `${n} parts, each its own transaction, then one that ties them together: at least 4 blocks`],
      ...(open < n ? [['Continues', `${n - open} of ${n} parts were sent before and are not paid again`]] : []),
      ['Chain', nameOf(net)], ['Fee', `about ${coins(net, all)} for everything`],
      ...(net === 'kot' ? [] : [['Outputs', `${coins(net, d.dust * (open + 1))} stay yours`]])], open < n ? 'Continue' : 'Send all', { chain: net, fee: x }));
    if (!ask) return null;
  } while (ask === 'again');
  const run = K.begin(`Inscribing ${f.name}`), tell = (t) => { X.msg(box, t, 'wait'); run.say(`${f.name}: ${t}`); };
  begun.put(rec);
  try {
    for (let round = 0; !ok.every(Boolean); round++) {
      if (round > 5) throw new Error('Some parts do not get into a block.');
      // gesendete, die weder im Mempool noch in einem gelesenen Block stehen, noch einmal
      const sent = rec.parts.filter((t, i) => t && !ok[i]);
      if (sent.length) {
        const { gone } = await X.api(net === 'kot' ? '/api/mbsplit' : '/api/ord/mbsplit', { chain: net, sent });
        if (gone.length) {
          for (let t = 0; t < 40; t++) { const st = await mb(net, 'mb_status', []); if (st.tip != null && st.height >= st.tip) break; await sleep(15); }
          ok = await there();
          rec.parts = rec.parts.map((t, i) => (gone.includes(t) && !ok[i] ? null : t));
        }
      }
      const need = rec.parts.map((t, i) => (t ? -1 : i)).filter((i) => i >= 0);
      if (need.length) {
        await coinsFor(net, box, k, rec, need.length, cost.value, fee.rate, same, tell, line);
        for (const [j, i] of need.entries()) {
          same();
          tell(`Step 2 of 3: sending part ${j + 1} of ${need.length} …`);
          rec.parts[i] = await sendPart(net, box, parts[i], fee, same, line);
          begun.put(rec);
        }
      }
      for (let t = 0; t < 120; t++) {
        ok = await there();
        if (ok.every(Boolean)) break;
        tell(`Step 2 of 3: ${ok.filter(Boolean).length} of ${n} parts are in a block … (${Math.floor(t / 4)} min)`);
        await sleep(15);
        same();
      }
    }
    tell('Step 3 of 3: tying the parts together …');
    same();
    const id = await sendCmd(net, box, { cmd: 'meta', head: { mime: f.mime, name: f.name, sha: C.hexToBytes(sha) }, parts: rec.parts }, what, [], { ask: false, fee, log: line });
    await waitFor(net, box, f.name, async () => !!(await mb(net, 'mb_inscription', [id, false])), id);
    begun.drop(rec);
    X.msg(box, `${f.name} is on the chain.`, 'ok');
    return id;
  } catch (e) {
    const go = 'pick the same file again to continue where it stopped.';
    throw Object.assign(e.moved ? halted(f.name, `Nothing is lost: go back to the wallet it belongs to and ${go}`) : new Error(`${e.message} Nothing is lost: ${go}`), { begun: true });
  } finally { run(); }
}
async function sendPart(net, box, data, fee, same, log) {
  for (let t = 0; ; t++) {
    same();
    try {
      const id = await sendCmd(net, box, { cmd: 'part', data }, '', [], { ask: false, fee, log });
      if (!id) throw new Error('The page is locked.');
      return id;
    } catch (e) {   // ein Commit fuer genau diesen Teil steht noch im Mempool (Unterbrechung zwischen Commit und Reveal)
      if (t > 60 || !/waits for its block/.test(e.message)) throw e;
      await sleep(30);
    }
  }
}

// Was die Regeln erlauben (rules.rs text_ok), in Bytes: Umlaute zaehlen zwei
const LIMITS = { upn: ['The name', 60], upa: ['The description', 280], upv: ['The version', 20], upg: ['The genre', 24], upp: ['Players', 20] };
/** Ein Textfeld der Maske, wie es auf die Kette kaeme: ohne Umbrueche und Steuerzeichen */
const textOf = (el, id) => el.querySelector(`#${id}`).value.replace(/[\s\u0000-\u001f\u007f-\u009f]+/g, ' ').trim();
/** Zu lange Texte -> Satz oder '' */
const tooLong = (el) => Object.entries(LIMITS).map(([id, [t, most]]) => [t, new TextEncoder().encode(textOf(el, id)).length - most]).filter(([, over]) => over > 0)
  .map(([t, over]) => `${t} is too long by ${over} (letters like ä count twice).`).join(' ');

/** Die Maske "Publish an app" in `el`; `back`: was "Back" tut (im Bereich Apps: zurueck zu den Details, E12); `rate`: Kette -> die im
 *  MoonBrix-Reiter gewaehlte Gebuehr (D11). Sie gehoert zur Maske: `setup` ruft jeder auf, der hier etwas braucht */
export async function draw(el, pick, { back = null, rate = null } = {}) {
  const rights = MB.APP_RIGHTS.map(([b, n]) => `<label class="chk"><input type="checkbox" data-r="${n}"> ${X.esc(n)}</label>`).join('');
  el.innerHTML = `<div class="box" id="upbox"><h2>Publish an app <span class="hx">MoonBrix</span></h2>${back ? '<p class="small"><button type="button" class="link" id="upback">← Back to the details</button></p>' : ''}
    <p class="muted small">The app belongs to one of your IPs on the chosen chain. The same name on the same IP again replaces it (a new version).</p>
    <label for="upc">Chain</label><select id="upc">${CHAINS.map(([k, n]) => `<option value="${k}"${k === pick ? ' selected' : ''}>${X.esc(n)}</option>`).join('')}</select>
    <label for="upip">IP</label><select id="upip"><option value="">Loading …</option></select>
    <label for="upn">Name</label><input id="upn" maxlength="60" placeholder="1–60 characters">
    <label for="upa">Description</label><textarea id="upa" rows="2" maxlength="280"></textarea>
    <div class="row2"><input id="upv" maxlength="20" placeholder="Version, e.g. 1.0"><input id="upg" maxlength="24" placeholder="Genre"><input id="upp" maxlength="20" placeholder="Players, e.g. 1-4"></div>
    <p class="msg err small" id="uplong"></p>
    <label for="upf">Play page (HTML file)</label><input id="upf" type="file" accept="text/html,.html">
    <label for="upcv">Cover (image, optional)</label><input id="upcv" type="file" accept="image/*">
    <label for="upic">Icon (image, optional)</label><input id="upic" type="file" accept="image/*">
    <p class="muted small">Asks for</p><div class="chips">${rights}</div>
    <div class="row"><button type="button" id="upgo">Publish</button></div>
    <p class="muted small">Each file goes into its own block, then the app itself: a few blocks in all. Files over <span id="upbig"></span> bytes are split into parts and take longer. Keep this tab open.</p></div>`;
  const ipSel = el.querySelector('#upip'), chainSel = el.querySelector('#upc');
  const loadIps = async () => {
    const net = chainSel.value;
    el.querySelector('#upbig').textContent = num(PART(net));
    ipSel.innerHTML = '<option value="">Loading …</option>';
    try {
      const m = await mb(net, 'mb_owner', [keysOf(net).addr]);
      const ips = (m && m.ips) || [];
      ipSel.innerHTML = ips.length ? ips.map((x) => `<option value="${X.esc(x.tld)} ${X.esc(x.ip)}">${X.esc(x.name || x.ip)}.${X.esc(x.tld)}</option>`).join('')
        : '<option value="">no IP on this chain – claim one first</option>';
    } catch (e) { ipSel.innerHTML = `<option value="">${X.esc(e.message)}</option>`; }
  };
  chainSel.onchange = loadIps;
  for (const id of Object.keys(LIMITS)) el.querySelector(`#${id}`).addEventListener('input', () => { el.querySelector('#uplong').textContent = tooLong(el); });
  if (back) el.querySelector('#upback').onclick = back;
  if (await X.unlock(el.querySelector('#upbox'), 'To find your IPs on all chains I need your password:')) await loadIps();
  el.querySelector('#upgo').onclick = async (ev) => {
    const box = el.querySelector('#upbox'), b = ev.currentTarget;
    b.disabled = true; jobs += 1;
    try { await publish(box, rate); } catch (err) { const e = err.moved && !err.begun ? halted(textOf(box, 'upn')) : err; X.msg(box, e.message); X.toast(e.message, 'err'); } finally { b.disabled = false; jobs -= 1; }
  };
}

async function fileBytes(input) {
  const f = input.files && input.files[0];
  return f ? { name: f.name, mime: f.type || 'application/octet-stream', data: new Uint8Array(await f.arrayBuffer()) } : null;
}

async function publish(box, rate) {
  const q = (s) => box.querySelector(s);
  const net = q('#upc').value, [tld, ip] = (q('#upip').value || '').split(' ');
  const name = textOf(box, 'upn');
  if (!tld || !ip) throw new Error('Pick one of your IPs on this chain (or claim one first).');
  if (!name) throw new Error('The app needs a name.');
  const play = await fileBytes(q('#upf'));
  if (!play) throw new Error('Pick the play page (an HTML file).');
  const cover = await fileBytes(q('#upcv')), icon = await fileBytes(q('#upic'));
  for (const f of [cover, icon]) if (f && !f.mime.startsWith('image/')) throw new Error(`${f.name} is not an image.`);
  for (const f of [play, cover, icon]) if (f && f.data.length > fileMax(net)) throw new Error(`${f.name}: ${num(f.data.length)} bytes – at most ${num(fileMax(net))} are possible.`);
  const long = tooLong(box);
  if (long) throw new Error(long);
  const rightsList = [...box.querySelectorAll('[data-r]')].filter((c) => c.checked).map((c) => c.dataset.r);
  const app = (ids) => ({ cmd: 'app', tld, ip, name, about: textOf(box, 'upa'), version: textOf(box, 'upv'), genre: textOf(box, 'upg'), players: textOf(box, 'upp'),
    play: ids.play, cover: ids.cover || '', icon: ids.icon || '', rights: MB.rightsBits(rightsList) });
  if (!await X.unlock(box, 'To publish I need your password (it signs):')) return;
  // Alles pruefen, BEVOR die erste Datei bezahlt ist (D8): der ganze Befehl laesst sich schreiben, und die IP gehoert einem noch
  const any = '0'.repeat(64), same = sameOwner(name), own = rate?.(net), fee = own ? { rate: own, own: true } : {};   // Gebuehrenfeld des MoonBrix-Reiters
  const cmd = app({ play: any, cover: cover && any, icon: icon && any });
  MB.encode(cmd);
  if (!((await mb(net, 'mb_owner', [keysOf(net).addr]))?.ips || []).some((x) => x.tld === tld && x.ip === ip)) throw new Error(`${ip}.${tld} is not yours any more.`);
  let run = null;
  const log = { kind: 'app', group: `app ${net} ${Date.now()}`, text: `Publish “${name}”`, sum: true };   // Dateien und App: ein Vorhaben
  try {
  const ids = {};
  for (const [k, f] of [['play', play], ['cover', cover], ['icon', icon]]) {
    if (!f) continue;
    same();
    const id = await putFile(net, box, f, `Inscribe ${k === 'play' ? 'the play page' : `the ${k}`}?`, fee, log);
    if (!id) { X.msg(box, run ? 'Cancelled – the files already sent stay on the chain and can be used again.' : 'Cancelled.', 'muted'); return; }
    ids[k] = id;
    run ||= K.begin(`Publishing “${name}”`);
    await waitFor(net, box, f.name, async () => !!(await mb(net, 'mb_inscription', [id, false])), id);
  }
  same();
  const id = await sendCmd(net, box, app(ids), `Publish “${name}”?`, [['On', `${ip}.${tld}`], ['Asks for', rightsList.join(', ') || 'nothing']], { fee, log });
  if (!id) { X.msg(box, 'Cancelled – the files stay on the chain and can be used again.', 'muted'); return; }
  await waitFor(net, box, name, async () => (await mb(net, 'mb_apps', [tld, ip])).some((a) => a.txid === id), id);
  X.msg(box, `“${name}” is published on ${ip}.${tld}. The operator of an arcade switches it on in the admin.`, 'ok');
  X.toast(`“${name}” is published.`);
  } finally { run?.(); }
}
