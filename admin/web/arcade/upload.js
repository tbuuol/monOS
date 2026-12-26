// App hochladen (Plan MoonBrix S4, Nutzer 2026-12-19 G1/H1/H2): wer eine App erstellt, waehlt die Kette – Kotia
// (OP_RETURN, bis 15.000 Bytes je Ausgabe, 6 je Transaktion), Litecoin Testnet oder Bitcoin Testnet (Taproot-Umschlag,
// Commit + Reveal wie eine Inschrift). Erst die Dateien (Befehl 13: Spielseite, Cover, Icon), je in einem eigenen Block,
// dann die App selbst (Befehl 27) auf einer eigenen IP derselben Kette. Die App gehoert der IP; gleicher Name auf
// derselben IP = neue Version, die alte verschwindet (keine alten Versionen).
//
// Grosse Dateien (Plan 2026-12-25, Paket 5): putFile teilt sie auf - eine Transaktion teilt die Coins auf, dann je Teil ein
// Befehl 14, zuletzt der Kopf (15). Senden ueber das Mesh fuer Ketten ohne eigenen Knoten (hier laufen alle drei selbst).
import * as C from './crypto.js?v=17';
import * as W from './wallet.js?v=15';
import * as T from './ordtx.js?v=3';
import * as D from './ord.js?v=18';
import * as MB from './moonbrix.js?v=4';

let X = null;
export function setup(ctx) { X = ctx; }

export const CHAINS = [['kot', 'Kotia'], ['ltctest', 'Litecoin Testnet'], ['btctest', 'Bitcoin Testnet'], ['ltc', 'Litecoin'], ['btc', 'Bitcoin']];

const cpOf = (net) => (X.chainParams()?.chains || []).find((c) => c.chain === net) || null;
/** Absender auf der Kette: Kotia = das Konto, sonst die Native-SegWit-Adresse (wie Ordinals) */
function keysOf(net) {
  if (net === 'kot') return { addr: X.acct().address };
  const c = cpOf(net);
  if (!c) throw new Error(`${net}: no chain parameters`);
  const words = X.acct().words;
  const seg = W.keyFor(words, c, 'native'), tap = W.keyFor(words, c, 'taproot');
  return { c, seg, tap, addr: W.addressOf(c, 'native', seg), segAddr: W.addressOf(c, 'native', seg), segScript: `0014${C.bytesToHex(seg.h160)}` };
}

/** Die Absender-Adresse auf `net` (Kotia: das Konto, sonst die Native-SegWit-Adresse) */
export function senderOn(net) { return keysOf(net).addr; }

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
 *  auf Kotia); `opts.ask === false`: der Nutzer hat diesen Schritt schon mit dem vorigen bestaetigt. */
export async function sendCmd(net, box, cmd, what, lines, opts = {}) {
  const pay = opts.pay || [], parent = opts.parent || '', ask = opts.ask !== false;
  if (net === 'kot') { const r = await X.mbSend(box, cmd, { what, lines, pay, parent, ask }); return r && r.txid; }
  const k = keysOf(net);
  if (cmd.to && cmd.to === k.segScript) throw new Error('This is your own address.');
  const payload = MB.encode(cmd);
  const h = await X.api(`/api/feehint?chain=${net}`).catch(() => ({}));
  const rate = opts.rate || X.rate?.(net) || h.min || 1;
  const o = await X.api('/api/ord/mb', { chain: net, address: k.segAddr, x: C.bytesToHex(T.xonly(k.tap.priv).x), payload: MB.hex(payload), rate,
    ...(pay.length ? { pay } : {}), ...(parent ? { parent } : {}) });
  const unit = cpOf(net)?.unit || net, coin = (v) => `${(v / 1e8).toFixed(8)} ${unit}`;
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
    if (ask && !await X.confirmCard(box, what, [...lines, ['Chain', cpOf(net)?.name || net], ['Fee', `${coin(tx.fee)} (${rate} sat/vByte)`]], 'Sign and send')) return null;
    return (await X.api('/api/ord/send', { chain: net, offer: o.offer, hex: s.hex })).txid;
  }
  if (pay.length || parent) throw new Error('This command is too large for an OP_RETURN here – shorten it (e.g. the message).');
  const s = D.checkAndSignCommit(o, k, mbCommit(k.tap.priv, payload));
  const fee = (o.commit ? o.commit.fee : 0) + o.reveal.fee;
  if (ask && !await X.confirmCard(box, what, [...lines, ['Chain', `${cpOf(net)?.name || net} (Taproot, commit + reveal)`], ['Fees', `${coin(fee)} (${rate} sat/vByte)`], ['Output', `${coin(o.postage)} stays yours`]], 'Sign and send')) return null;
  if (o.phase === 'commit') await X.api('/api/ord/send', { chain: net, offer: o.commit_offer, hex: s.commit.hex });
  return (await X.api('/api/ord/send', { chain: net, offer: o.reveal_offer, hex: s.reveal.hex })).txid;
}

/** Warten, bis MoonBrix den Befehl gelesen hat (die naechste Transaktion braucht bestaetigte Coins) */
async function waitFor(net, box, label, check) {
  for (let n = 0; n < 240; n++) {
    if (await check().catch(() => false)) return;
    X.msg(box, `${label}: waiting for the next block … (${Math.floor((n * 15) / 60)} min)`, 'wait');
    await new Promise((r) => setTimeout(r, 15000));
  }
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

// Angefangene grosse Dateien, damit nach einer Unterbrechung nichts doppelt bezahlt wird: nur Kette, Pruefsumme und
// txids der Teile (alles oeffentlich), nie die Datei, eine Adresse oder ein Schluessel.
const begun = {
  key: () => `arcade-mbfile:${C.bytesToHex(C.sha256(new TextEncoder().encode(`arcade-local:${X.acct().login.pubkey}`))).slice(0, 24)}`,
  all() { try { return JSON.parse(localStorage.getItem(begun.key()) || '[]'); } catch { return []; } },
  find: (net, sha) => begun.all().find((x) => x.net === net && x.sha === sha && x.part === PART(net)),
  put(rec) { begun.save([rec, ...begun.all().filter((x) => x.net !== rec.net || x.sha !== rec.sha)].slice(0, 10)); },
  drop(rec) { begun.save(begun.all().filter((x) => x.net !== rec.net || x.sha !== rec.sha)); },
  save(l) { try { localStorage.setItem(begun.key(), JSON.stringify(l)); } catch { /* egal */ } },
};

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
async function coinsFor(net, box, k, rec, n, value, rate) {
  let again = !!rec.split;   // gleich nach dem Block kennt der Index die neuen Coins noch nicht: erst noch einmal fragen
  for (let turn = 0; turn < 480; turn++) {
    let o, hex, fee = 0;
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
      const r = await X.api(net === 'kot' ? '/api/chainsend' : '/api/ord/send', { chain: net, offer: o.offer, hex });
      rec.split = r.txid; begun.put(rec);
    }
    X.msg(box, `Step 1 of 3: your coins are being split into ${n} pieces, waiting for the next block … (${Math.floor(turn / 4)} min)`, 'wait');
    await sleep(15);
  }
  throw new Error('The coins are still not in a block after two hours.');
}
function checkSplit(tx, own) {
  if (tx.inputs.some((i) => i.script !== own) || tx.outputs.some((x) => x.script !== own)) throw new Error('The offer moves coins somewhere else than to yourself – nothing signed.');
}

/** Eine Datei einschreiben -> ihre id (txid) oder null (abgebrochen). Passt sie in eine Transaktion, ist es genau eine */
export async function putFile(net, box, f, what) {
  const P = PART(net), n = Math.ceil(f.data.length / P);
  if (!f.data.length) throw new Error(`${f.name} is empty.`);
  if (n > MOST) throw new Error(`${f.name}: ${num(f.data.length)} bytes – at most ${num(fileMax(net))} are possible.`);
  if (n === 1) return sendCmd(net, box, { cmd: 'inscribe', mime: f.mime, name: f.name, data: f.data }, what, [['File', `${f.name} (${f.mime}, ${num(f.data.length)} bytes)`]]);
  const k = keysOf(net), sha = shaOf(f.data), parts = Array.from({ length: n }, (_, i) => f.data.subarray(i * P, (i + 1) * P)), hashes = parts.map(shaOf);
  const old = begun.find(net, sha), rec = old || { net, sha, part: P, split: '', parts: Array(n).fill(null) };
  /** Welche Teile stehen schon in einem Block: derselbe Inhalt, vom selben Absender (sonst gilt der Kopf nicht) */
  const there = async () => {
    const at = rec.parts.map((t, i) => [t, i]).filter(([t]) => t), ok = Array(n).fill(false);
    const l = at.length ? await mb(net, 'mb_parts', [at.map(([t]) => t)]) : [];
    at.forEach(([, i], j) => { ok[i] = !!l[j] && l[j].sha === hashes[i] && l[j].sender === k.addr; });
    return ok;
  };
  const h = await X.api(`/api/feehint?chain=${net}`).catch(() => ({})), rate = X.rate?.(net) || h.min || (net === 'kot' ? 10 : 1);
  const d = await X.api(`/api/dust?chain=${net}&address=${encodeURIComponent(k.addr)}`);
  if (!Number.isFinite(d.dust)) throw new Error('The dust limit of the chain is not readable.');
  let ok = await there();
  const cost = partCost(net, k, P, rate, d.dust), open = rec.parts.filter((t) => !t).length, unit = net === 'kot' ? 'KOT' : cpOf(net)?.unit || net;
  const all = open * cost.fee + Math.ceil((200 + 34 * open + 300 + 32 * n) * rate), coin = (v) => `${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')} ${unit}`;
  if (!await X.confirmCard(box, what, [['File', `${f.name} (${f.mime}, ${num(f.data.length)} bytes)`],
    ['How', `${n} parts, each its own transaction, then one that ties them together: at least 4 blocks`],
    ...(open < n ? [['Continues', `${n - open} of ${n} parts were sent before and are not paid again`]] : []),
    ['Chain', net === 'kot' ? 'Kotia' : cpOf(net)?.name || net], ['Fees in all', `about ${coin(all)}`],
    ...(net === 'kot' ? [] : [['Outputs', `${coin(d.dust * (open + 1))} stay yours`]])], open < n ? 'Continue' : 'Send all')) return null;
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
        await coinsFor(net, box, k, rec, need.length, cost.value, rate);
        for (const [j, i] of need.entries()) {
          X.msg(box, `Step 2 of 3: sending part ${j + 1} of ${need.length} …`, 'wait');
          rec.parts[i] = await sendPart(net, box, parts[i]);
          begun.put(rec);
        }
      }
      for (let t = 0; t < 120; t++) {
        ok = await there();
        if (ok.every(Boolean)) break;
        X.msg(box, `Step 2 of 3: ${ok.filter(Boolean).length} of ${n} parts are in a block … (${Math.floor(t / 4)} min)`, 'wait');
        await sleep(15);
      }
    }
    X.msg(box, 'Step 3 of 3: tying the parts together …', 'wait');
    const id = await sendCmd(net, box, { cmd: 'meta', head: { mime: f.mime, name: f.name, sha: C.hexToBytes(sha) }, parts: rec.parts }, what, [], { ask: false });
    await waitFor(net, box, f.name, async () => !!(await mb(net, 'mb_inscription', [id, false])));
    begun.drop(rec);
    X.msg(box, `${f.name} is on the chain.`, 'ok');
    return id;
  } catch (e) { throw new Error(`${e.message} Nothing is lost: pick the same file again to continue where it stopped.`); }
}
async function sendPart(net, box, data) {
  for (let t = 0; ; t++) {
    try {
      const id = await sendCmd(net, box, { cmd: 'part', data }, '', [], { ask: false });
      if (!id) throw new Error('The page is locked.');
      return id;
    } catch (e) {   // ein Commit fuer genau diesen Teil steht noch im Mempool (Unterbrechung zwischen Commit und Reveal)
      if (t > 60 || !/waits for its block/.test(e.message)) throw e;
      await sleep(30);
    }
  }
}

/** Die Maske "Publish an app" in `el` */
export async function draw(el, pick) {
  const rights = MB.APP_RIGHTS.map(([b, n]) => `<label class="chk"><input type="checkbox" data-r="${n}"> ${X.esc(n)}</label>`).join('');
  el.innerHTML = `<div class="box" id="upbox"><h2>Publish an app <span class="hx">MoonBrix</span></h2>
    <p class="muted small">The app belongs to one of your IPs on the chosen chain. The same name on the same IP again replaces it (a new version).</p>
    <label for="upc">Chain</label><select id="upc">${CHAINS.map(([k, n]) => `<option value="${k}"${k === pick ? ' selected' : ''}>${X.esc(n)}</option>`).join('')}</select>
    <label for="upip">IP</label><select id="upip"><option value="">Loading …</option></select>
    <label for="upn">Name</label><input id="upn" maxlength="60" placeholder="1–60 characters">
    <label for="upa">Description</label><textarea id="upa" rows="2" maxlength="280"></textarea>
    <div class="row2"><input id="upv" maxlength="20" placeholder="Version, e.g. 1.0"><input id="upg" maxlength="24" placeholder="Genre"><input id="upp" maxlength="20" placeholder="Players, e.g. 1-4"></div>
    <label for="upf">Play page (HTML file)</label><input id="upf" type="file" accept="text/html,.html">
    <label for="upcv">Cover (image, optional)</label><input id="upcv" type="file" accept="image/*">
    <label for="upic">Icon (image, optional)</label><input id="upic" type="file" accept="image/*">
    <p class="muted small">Asks for</p><div class="chips">${rights}</div>
    <div class="row"><button type="button" id="upgo">Publish</button></div>
    <p class="muted small">Each file goes into its own block, then the app itself: a few blocks in all. Files over ${num(PART(pick || 'kot'))} bytes are split into parts and take longer. Keep this tab open.</p></div>`;
  const ipSel = el.querySelector('#upip'), chainSel = el.querySelector('#upc');
  const loadIps = async () => {
    const net = chainSel.value;
    ipSel.innerHTML = '<option value="">Loading …</option>';
    try {
      const m = await mb(net, 'mb_owner', [keysOf(net).addr]);
      const ips = (m && m.ips) || [];
      ipSel.innerHTML = ips.length ? ips.map((x) => `<option value="${X.esc(x.tld)} ${X.esc(x.ip)}">${X.esc(x.name || x.ip)}.${X.esc(x.tld)}</option>`).join('')
        : '<option value="">no IP on this chain – claim one first</option>';
    } catch (e) { ipSel.innerHTML = `<option value="">${X.esc(e.message)}</option>`; }
  };
  chainSel.onchange = loadIps;
  if (await X.unlock(el.querySelector('#upbox'), 'To find your IPs on all chains I need your password:')) loadIps();
  el.querySelector('#upgo').onclick = () => publish(el.querySelector('#upbox')).catch((e) => { X.msg(el.querySelector('#upbox'), e.message); X.toast(e.message, 'err'); });
}

async function fileBytes(input) {
  const f = input.files && input.files[0];
  return f ? { name: f.name, mime: f.type || 'application/octet-stream', data: new Uint8Array(await f.arrayBuffer()) } : null;
}

async function publish(box) {
  const q = (s) => box.querySelector(s);
  const net = q('#upc').value, [tld, ip] = (q('#upip').value || '').split(' ');
  const name = q('#upn').value.trim();
  if (!tld || !ip) throw new Error('Pick one of your IPs on this chain (or claim one first).');
  if (!name) throw new Error('The app needs a name.');
  const play = await fileBytes(q('#upf'));
  if (!play) throw new Error('Pick the play page (an HTML file).');
  const cover = await fileBytes(q('#upcv')), icon = await fileBytes(q('#upic'));
  for (const f of [cover, icon]) if (f && !f.mime.startsWith('image/')) throw new Error(`${f.name} is not an image.`);
  for (const f of [play, cover, icon]) if (f && f.data.length > fileMax(net)) throw new Error(`${f.name}: ${num(f.data.length)} bytes – at most ${num(fileMax(net))} are possible.`);
  if (!await X.unlock(box, 'To publish I need your password (it signs):')) return;
  const ids = {};
  for (const [k, f] of [['play', play], ['cover', cover], ['icon', icon]]) {
    if (!f) continue;
    const id = await putFile(net, box, f, `Inscribe ${k === 'play' ? 'the play page' : `the ${k}`}?`);
    if (!id) { X.msg(box, 'Cancelled.', 'muted'); return; }
    ids[k] = id;
    await waitFor(net, box, f.name, async () => !!(await mb(net, 'mb_inscription', [id, false])));
  }
  const rightsList = [...box.querySelectorAll('[data-r]')].filter((c) => c.checked).map((c) => c.dataset.r);
  const cmd = { cmd: 'app', tld, ip, name, about: q('#upa').value.trim(), version: q('#upv').value.trim(), genre: q('#upg').value.trim(), players: q('#upp').value.trim(),
    play: ids.play, cover: ids.cover || '', icon: ids.icon || '', rights: MB.rightsBits(rightsList) };
  const id = await sendCmd(net, box, cmd, `Publish “${name}”?`, [['On', `${ip}.${tld}`], ['Asks for', rightsList.join(', ') || 'nothing']]);
  if (!id) { X.msg(box, 'Cancelled – the files stay on the chain and can be used again.', 'muted'); return; }
  await waitFor(net, box, name, async () => (await mb(net, 'mb_apps', [tld, ip])).some((a) => a.txid === id));
  X.msg(box, `“${name}” is published on ${ip}.${tld}. The operator of an arcade switches it on in the admin.`, 'ok');
  X.toast(`“${name}” is published.`);
}
