// MWEB-Reiter auf tLTC (Nutzer 2026-12-21, Plan /state/log/mweb-plan-2026-12-21.md): die Box gibt jedem denselben
// ganzen MWEB-Index (/api/mweb), die Seite scannt ihn hier mit dem Scan-Key – Scan- und Spend-Key verlassen den
// Browser nie. Ergebnis: Guthaben und vollstaendige History (jeder eigene Ausgang mit Block, jedes Ausgeben mit Block).
// Nichts davon wird gespeichert (Regel: nach dem Neuladen nichts Geheimes): nach dem Neuladen wird neu geladen und gescannt.
// Senden (MWEB -> MWEB, Peg-in, Peg-out) kommt gesondert.
import * as M from './mwebcore.js?v=1';
import * as C from './crypto.js?v=15';

let X = null;
export function setup(helpers) { X = helpers; }

const CHAIN = 'ltctest';
/** Unteradressen, die gescannt werden: 0 Wechselgeld, 1 Peg-in, ab 2 Empfang (wie Litecoin Core) */
const LOOK = 100;
const RECEIVE = 2;
const REC = 157;

let st = null;      // {words, keys, subs, address, height, coins: Map id -> coin, inputs: [Uint8Array], times: Map, scanned}
let busy = false;

const coin = (v) => {
  const s = BigInt(v);
  const neg = s < 0n, a = neg ? -s : s;
  return `${neg ? '−' : ''}${a / 100000000n}.${(a % 100000000n).toString().padStart(8, '0')} tLTC`;
};

function keysFor(words) {
  const keys = M.keysOf(words);
  const subs = [];
  for (let i = 0; i < LOOK; i++) subs.push([C.bytesToHex(M.subaddress(keys, i).B.toBytes(true)), i]);
  return { keys, subs, address: M.addressOf(M.subaddress(keys, RECEIVE)) };
}

function b64bytes(s) {
  const bin = atob(s);
  const o = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) o[i] = bin.charCodeAt(i);
  return o;
}

/** Worker fuer den Scan (je Kern einer, hoechstens 8) */
function pool(a, subs) {
  const n = Math.max(1, Math.min(8, (navigator.hardwareConcurrency || 2) - 1));
  const ws = [];
  let job = 0;
  const wait = new Map();
  for (let i = 0; i < n; i++) {
    const w = new Worker(new URL('./mwebscan.js?v=1', import.meta.url), { type: 'module' });
    w.onmessage = (ev) => { const m = ev.data; if (m.job !== undefined) { wait.get(m.job)?.(m); wait.delete(m.job); } };
    w.postMessage({ init: true, a: a.toString(16).padStart(64, '0'), subs });
    ws.push(w);
  }
  return {
    scan(recs, heights) {
      const id = job++;
      const w = ws[id % ws.length];
      return new Promise((res) => { wait.set(id, res); w.postMessage({ job: id, recs: recs.buffer, heights }, [recs.buffer]); });
    },
    close() { ws.forEach((w) => w.terminate()); },
  };
}

/** Seiten ab Block `from` laden und scannen; `show` meldet den Fortschritt */
async function load(from, show) {
  const p = pool(st.keys.a, st.subs);
  const jobs = [];
  let after = '', bytes = 0, outs = 0, height = st.height;
  try {
    for (;;) {
      const r = await X.api(`/api/mweb?chain=${CHAIN}&op=data&from=${from}&after=${after}`);
      height = r.height;
      const d = b64bytes(r.data || '');
      bytes += d.length;
      const recs = [], hs = [];
      for (let i = 0; i + 7 <= d.length;) {
        const kind = String.fromCharCode(d[i]);
        const h = d[i + 1] | (d[i + 2] << 8) | (d[i + 3] << 16) | (d[i + 4] << 24);
        const len = d[i + 5] | (d[i + 6] << 8);
        const v = d.subarray(i + 7, i + 7 + len);
        i += 7 + len;
        if (kind === 'O' && len === REC) { recs.push(v); hs.push(h >>> 0); }
        else if (kind === 'I' && len === 32) { const x = new Uint8Array(36); x.set(v); x.set([h & 255, (h >>> 8) & 255, (h >>> 16) & 255, (h >>> 24) & 255], 32); st.inputs.push(x); }
        else if (kind === 'T' && len === 4) st.times.set(h >>> 0, (v[0] | (v[1] << 8) | (v[2] << 16) | (v[3] << 24)) >>> 0);
      }
      outs += recs.length;
      // in Stuecken von 500 an die Worker
      for (let s = 0; s < recs.length; s += 500) {
        const part = recs.slice(s, s + 500);
        const buf = new Uint8Array(part.length * REC);
        part.forEach((x, j) => buf.set(x, j * REC));
        jobs.push(p.scan(buf, hs.slice(s, s + 500)).then((m) => { st.scanned += m.n; m.found.forEach((f) => st.coins.set(f.id, { ...f, value: BigInt(f.value) })); show(); }));
      }
      show(`Loaded ${(bytes / 1048576).toFixed(1)} MB (${outs.toLocaleString()} outputs) …`);
      if (!r.next) break;
      after = r.next;
    }
    await Promise.all(jobs);
  } finally {
    p.close();
  }
  st.height = height;
  spent();
}

/** Welche eigenen Ausgaenge ausgegeben sind: die Eingaenge nach ihren Output-IDs durchsehen */
function spent() {
  const own = new Map();
  for (const c of st.coins.values()) own.set(c.id.slice(0, 8), c);
  for (const x of st.inputs) {
    const pre = C.bytesToHex(x.subarray(0, 4));
    const c = own.get(pre);
    if (c && C.bytesToHex(x.subarray(0, 32)) === c.id) c.spent = x[32] | (x[33] << 8) | (x[34] << 16) | (x[35] << 24);
  }
}

function when(h) {
  const t = st.times.get(h);
  return t ? new Date(t * 1000).toLocaleString() : '';
}

/** History: je Block, was ankam und was ausgegeben wurde */
function history() {
  const by = new Map();
  const at = (h) => { if (!by.has(h)) by.set(h, { h, inV: 0n, outV: 0n, ins: 0, outs: 0, pegin: false }); return by.get(h); };
  for (const c of st.coins.values()) {
    const e = at(c.height); e.inV += c.value; e.ins++; if (c.index === 1) e.pegin = true;
    if (c.spent) { const s = at(c.spent); s.outV += c.value; s.outs++; }
  }
  return [...by.values()].sort((x, y) => y.h - x.h);
}

function draw(el, note) {
  if (!st) return;
  const coins = [...st.coins.values()];
  const free = coins.filter((c) => !c.spent);
  const bal = free.reduce((s, c) => s + c.value, 0n);
  const rows = history().map((e) => {
    const net = e.inV - e.outV;
    const what = e.pegin ? 'Peg-in' : net >= 0n ? (e.outs ? 'Received (and spent)' : 'Received') : 'Sent (incl. fee)';
    const parts = [e.ins ? `${e.ins} coin${e.ins > 1 ? 's' : ''} in` : '', e.outs ? `${e.outs} coin${e.outs > 1 ? 's' : ''} spent` : ''].filter(Boolean).join(' · ');
    return `<div class="li"><div><b>${X.esc(what)}</b><div class="muted small">Block ${e.h.toLocaleString('en-US')}${when(e.h) ? ` · ${X.esc(when(e.h))}` : ''}${parts ? ` · ${parts}` : ''}</div></div>
      <div class="amt ${net >= 0n ? 'pos' : 'neg'}">${net >= 0n ? '+' : ''}${coin(net)}</div></div>`;
  }).join('');
  el.innerHTML = `<h2>MWEB</h2>
    <p class="muted small">${note ? X.esc(note) : `Scanned ${st.scanned.toLocaleString()} MWEB outputs up to block ${Number(st.height || 0).toLocaleString()} – here in this browser, with your scan key.`}</p>
    <div class="kv"><b>Balance</b><span class="amt">${coin(bal)}</span><b>Coins</b><span>${free.length} unspent, ${coins.length - free.length} spent</span></div>
    <div class="row"><button type="button" id="mwre" ${busy ? 'disabled' : ''}>Look for new blocks</button></div>
    <h3>History</h3>
    ${rows ? `<div class="list">${rows}</div>` : '<p class="muted">No MWEB coins for this wallet yet.</p>'}`;
  el.querySelector('#mwre').onclick = () => run(el, st.height + 1);
}

async function run(el, from) {
  if (busy) return;
  busy = true;
  let last = 0;
  const show = (note) => { const t = Date.now(); if (note || t - last > 400) { last = t; draw(el, note || `Scanning … ${st.scanned.toLocaleString()} outputs checked, ${st.coins.size} found`); } };
  try {
    await load(from, show);
  } catch (e) {
    X.toast(e.message, 'err');
  } finally {
    busy = false;
    draw(el);
  }
}

export async function pane(el, act) {
  const a = X.acct();
  if (!a) {
    st = null;
    el.innerHTML = '<h2>MWEB</h2><p class="muted">Unlock the page: your MWEB keys come from your 12 words and stay in this browser. The box sends everyone the same whole MWEB index; this page scans it here.</p>';
    act.innerHTML = '<p class="muted">Unlock the page to see your MWEB address.</p>';
    return;
  }
  if (!st || st.words !== a.words) {
    const k = keysFor(a.words);
    st = { words: a.words, keys: k.keys, subs: k.subs, address: k.address, height: 0, coins: new Map(), inputs: [], times: new Map(), scanned: 0 };
  }
  act.innerHTML = `<label>Your MWEB address (tLTC)</label><p class="mono small" style="word-break:break-all">${X.esc(st.address)}</p>
    <p><button type="button" id="mwcopy">Copy</button></p>
    <p class="muted small">Receiving works now. Sending from MWEB (and peg-in from your tLTC coins) comes in a separate step.</p>
    <p class="muted small">Your scan and spend keys never leave this browser. Nothing of the scan is stored: after a reload the page loads and scans again.</p>`;
  act.querySelector('#mwcopy').onclick = () => navigator.clipboard?.writeText(st.address).then(() => X.toast('Copied', 'ok'));
  if (st.height) return draw(el);
  try {
    const s = await X.api(`/api/mweb?chain=${CHAIN}&op=status`);
    if (s.height < s.first) {
      el.innerHTML = `<h2>MWEB</h2><p class="muted">The box is still building its MWEB index (block ${Number(s.height).toLocaleString()}). Try again later.</p>`;
      return;
    }
  } catch (e) {
    el.innerHTML = `<h2>MWEB</h2><p class="muted">${X.esc(e.message)}</p>`;
    return;
  }
  draw(el, 'Loading the MWEB index …');
  run(el, 0);
}
