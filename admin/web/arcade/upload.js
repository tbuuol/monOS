// App hochladen (Plan MoonBrix S4, Nutzer 2026-12-19 G1/H1/H2): wer eine App erstellt, waehlt die Kette – Kotia
// (OP_RETURN, bis 15.000 Bytes je Ausgabe, 6 je Transaktion), Litecoin Testnet oder Bitcoin Testnet (Taproot-Umschlag,
// Commit + Reveal wie eine Inschrift). Erst die Dateien (Befehl 13: Spielseite, Cover, Icon), je in einem eigenen Block,
// dann die App selbst (Befehl 27) auf einer eigenen IP derselben Kette. Die App gehoert der IP; gleicher Name auf
// derselben IP = neue Version, die alte verschwindet (keine alten Versionen).
//
// Noch nicht: Dateien ueber mehrere Transaktionen (Teile 14 + Metadateien 15); eine Datei muss in eine Transaktion
// passen. Senden ueber das Mesh fuer Ketten ohne eigenen Knoten (hier laufen alle drei selbst).
import * as C from './crypto.js?v=15';
import * as W from './wallet.js?v=13';
import * as T from './ordtx.js?v=2';
import * as D from './ord.js?v=13';
import * as MB from './moonbrix.js?v=2';

let X = null;
export function setup(ctx) { X = ctx; }

export const CHAINS = [['kot', 'Kotia'], ['ltctest', 'Litecoin Testnet'], ['btctest', 'Bitcoin Testnet'], ['ltc', 'Litecoin']];
const KOT_MAX = 15000 * 6 - 200;   // was ein Inscribe-Befehl auf Kotia hoechstens traegt (Rand fuer Typ/Name/Pushes)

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
 *  `opts.target`: Adresse, die der Befehl meint (ein Ausgang mit Staub); `opts.pay`: [{to, value}] Zahlungen in derselben
 *  Transaktion (TLD-Claim). Beides nur ueber OP_RETURN (Nutzer 2026-12-20: MoonBrix-Werkzeuge auf tLTC/LTC).
 *  `opts.parent`: eigene unbestaetigte Transaktion, deren Wechselgeld diese ausgibt (steht im Block danach; Name-Claim wie
 *  auf Kotia); `opts.ask === false`: der Nutzer hat diesen Schritt schon mit dem vorigen bestaetigt. */
export async function sendCmd(net, box, cmd, what, lines, opts = {}) {
  const target = opts.target || '', pay = opts.pay || [], parent = opts.parent || '', ask = opts.ask !== false;
  if (net === 'kot') { const r = await X.mbSend(box, cmd, { what, lines, target, pay, parent, ask }); return r && r.txid; }
  const k = keysOf(net), payload = MB.encode(cmd);
  const h = await X.api(`/api/feehint?chain=${net}`).catch(() => ({}));
  const rate = h.min || 1;
  const o = await X.api('/api/ord/mb', { chain: net, address: k.segAddr, x: C.bytesToHex(T.xonly(k.tap.priv).x), payload: MB.hex(payload), rate,
    ...(target ? { target } : {}), ...(pay.length ? { pay } : {}), ...(parent ? { parent } : {}) });
  const unit = cpOf(net)?.unit || net, coin = (v) => `${(v / 1e8).toFixed(8)} ${unit}`;
  if (o.via === 'opreturn') {
    const tx = o.tx, ret = tx.outputs.filter((x) => x.script.startsWith('6a')), own = k.segScript;
    if (tx.inputs.some((i) => i.script !== own)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
    if (ret.some((x) => x.value !== 0) || !MB.carries(ret.map((x) => x.script), payload)) throw new Error('The offer does not carry exactly your command – nothing signed.');
    // ausser OP_RETURN und Wechselgeld genau: das Ziel, dann jede Zahlung mit ihrem Betrag (wie mbCheck auf Kotia);
    // eine Zahlung an die eigene Adresse ist von Wechselgeld nicht zu trennen -> die eigenen Ausgaben tragen sie mit
    const sc = (a) => T.scriptOf(cpOf(net), a);
    const toSelf = pay.filter((p) => sc(p.to) === own).reduce((a, p) => a + p.value, 0);
    if (toSelf && tx.outputs.filter((x) => x.script === own).reduce((a, x) => a + x.value, 0) < toSelf) throw new Error('The offer does not pay the fee to your own address – nothing signed.');
    const want = [...(target ? [[sc(target), null]] : []), ...pay.filter((p) => sc(p.to) !== own).map((p) => [sc(p.to), p.value])];
    const rest = tx.outputs.filter((x) => !x.script.startsWith('6a') && x.script !== own);
    if (rest.length !== want.length || rest.some((x, i) => x.script !== want[i][0] || (want[i][1] != null && x.value !== want[i][1]))) throw new Error('The offer pays someone else – nothing signed.');
    const s = W.signMeasured(tx, k.seg, 'native');
    if (ask && !await X.confirmCard(box, what, [...lines, ['Chain', cpOf(net)?.name || net], ['Fee', coin(tx.fee)]], 'Sign and send')) return null;
    return (await X.api('/api/ord/send', { chain: net, offer: o.offer, hex: s.hex })).txid;
  }
  if (target || pay.length || parent) throw new Error('This command is too large for an OP_RETURN here – shorten it (e.g. the message).');
  const s = D.checkAndSignCommit(o, k, mbCommit(k.tap.priv, payload));
  const fee = (o.commit ? o.commit.fee : 0) + o.reveal.fee;
  if (!await X.confirmCard(box, what, [...lines, ['Chain', `${cpOf(net)?.name || net} (Taproot, commit + reveal)`], ['Fees', coin(fee)], ['Output', `${coin(o.postage)} stays yours`]], 'Sign and send')) return null;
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
    <p class="muted small">Each file is one transaction in its own block, then the app itself: a few blocks in all. Keep this tab open.</p></div>`;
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
  for (const f of [play, cover, icon]) if (f && net === 'kot' && f.data.length > KOT_MAX) throw new Error(`${f.name}: ${f.data.length.toLocaleString('en-GB')} bytes – on Kotia one file can have at most about ${KOT_MAX.toLocaleString('en-GB')} bytes for now.`);
  if (!await X.unlock(box, 'To publish I need your password (it signs):')) return;
  const ids = {};
  for (const [k, f] of [['play', play], ['cover', cover], ['icon', icon]]) {
    if (!f) continue;
    const id = await sendCmd(net, box, { cmd: 'inscribe', mime: f.mime, name: f.name, data: f.data }, `Inscribe ${k === 'play' ? 'the play page' : `the ${k}`}?`,
      [['File', `${f.name} (${f.mime}, ${f.data.length.toLocaleString('en-GB')} bytes)`]]);
    if (!id) { X.msg(box, 'Cancelled.', 'muted'); return; }
    ids[k] = id;
    await waitFor(net, box, f.name, async () => !!(await mb(net, 'mb_inscription', [id])));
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
