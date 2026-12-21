// MWEB im Wallet (Nutzer 2026-12-21): auf tLTC ein vierter Adresstyp neben Legacy, Nested SegWit und Native SegWit.
// Die Box gibt jedem denselben ganzen MWEB-Index (/api/mweb), diese Seite scannt ihn hier mit dem Scan-Key – Scan- und
// Spend-Key verlassen den Browser nie (der Spend-Key wird nicht einmal behalten). Konto, Coins (mit vollstaendiger
// History) und Receive zeigt app.js mit den Funktionen hier. Nichts wird gespeichert (Regel: nach dem Neuladen nichts
// Geheimes): nach dem Neuladen wird neu geladen und gescannt. Senden (MWEB -> MWEB, Peg-in, Peg-out) kommt gesondert.
import * as M from './mwebcore.js?v=1';
import * as C from './crypto.js?v=15';

let X = null;
/** helpers: {api, esc, acct, changed} – changed(): Konto und Coins neu zeichnen, wenn MWEB gerade gewaehlt ist */
export function setup(helpers) { X = helpers; }

/** Ketten mit MWEB-Index auf dieser Box (erst tLTC) */
export const CHAINS = ['ltctest'];
/** Unteradressen, die gescannt werden: 0 Wechselgeld, 1 Peg-in, ab 2 Empfang (wie Litecoin Core) */
const LOOK = 100;
const RECEIVE = 2;
const REC = 157;

let st = null;      // {words, chain, a, subs, address, height, coins: Map id -> coin, inputs: [Uint8Array], times, scanned, outputs, error}
let busy = false;

/** Betrag in Satoshi (BigInt) als Zahl mit 8 Stellen */
export const amount = (v) => {
  const neg = v < 0n, a = neg ? -v : v;
  return `${neg ? '−' : ''}${a / 100000000n}.${(a % 100000000n).toString().padStart(8, '0')}`;
};

function state(chain) {
  const a = X.acct();
  if (!a) { st = null; return null; }
  if (!st || st.words !== a.words || st.chain !== chain) {
    const keys = M.keysOf(a.words);
    const subs = [];
    for (let i = 0; i < LOOK; i++) subs.push([C.bytesToHex(M.subaddress(keys, i).B.toBytes(true)), i]);
    st = { words: a.words, chain, a: keys.a, subs, address: M.addressOf(M.subaddress(keys, RECEIVE)), height: 0, coins: new Map(), inputs: [], times: new Map(), scanned: 0, outputs: 0, error: '', started: false };
  }
  return st;
}

/** Die MWEB-Empfangsadresse (tmweb1…), null solange gesperrt */
export function address(chain) { return state(chain)?.address || null; }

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

/** Seiten ab Block `from` laden und scannen */
async function load(s, from) {
  let p = null;
  const jobs = [];
  let after = '', height = s.height;
  try {
    for (;;) {
      const r = await X.api(`/api/mweb?chain=${s.chain}&op=data&from=${from}&after=${after}`);
      height = r.height;
      const d = b64bytes(r.data || '');
      const recs = [], hs = [];
      for (let i = 0; i + 7 <= d.length;) {
        const kind = String.fromCharCode(d[i]);
        const h = (d[i + 1] | (d[i + 2] << 8) | (d[i + 3] << 16) | (d[i + 4] << 24)) >>> 0;
        const len = d[i + 5] | (d[i + 6] << 8);
        const v = d.subarray(i + 7, i + 7 + len);
        i += 7 + len;
        if (kind === 'O' && len === REC) { recs.push(v); hs.push(h); }
        else if (kind === 'I' && len === 32) { const x = new Uint8Array(36); x.set(v); x.set([h & 255, (h >>> 8) & 255, (h >>> 16) & 255, (h >>> 24) & 255], 32); s.inputs.push(x); }
        else if (kind === 'T' && len === 4) s.times.set(h, (v[0] | (v[1] << 8) | (v[2] << 16) | (v[3] << 24)) >>> 0);
      }
      s.outputs += recs.length;
      if (recs.length && !p) p = pool(s.a, s.subs);
      for (let k = 0; k < recs.length; k += 500) {
        const part = recs.slice(k, k + 500);
        const buf = new Uint8Array(part.length * REC);
        part.forEach((x, j) => buf.set(x, j * REC));
        jobs.push(p.scan(buf, hs.slice(k, k + 500)).then((m) => {
          s.scanned += m.n;
          m.found.forEach((f) => s.coins.set(f.id, { ...f, value: BigInt(f.value) }));
          tick();
        }));
      }
      if (!r.next) break;
      after = r.next;
    }
    await Promise.all(jobs);
  } finally {
    p?.close();
  }
  s.height = height;
  spent(s);
}

/** Welche eigenen Ausgaenge ausgegeben sind: die Eingaenge nach ihren Output-IDs durchsehen */
function spent(s) {
  const own = new Map();
  for (const c of s.coins.values()) own.set(c.id.slice(0, 8), c);
  for (const x of s.inputs) {
    const c = own.get(C.bytesToHex(x.subarray(0, 4)));
    if (c && C.bytesToHex(x.subarray(0, 32)) === c.id) c.spent = (x[32] | (x[33] << 8) | (x[34] << 16) | (x[35] << 24)) >>> 0;
  }
}

let last = 0;
function tick(force) {
  const t = Date.now();
  if (force || t - last > 500) { last = t; X.changed(); }
}

/** Laden + Scannen anstossen: beim ersten Mal den ganzen Index, danach nur neue Bloecke */
export async function update(chain) {
  const s = state(chain);
  if (!s || busy) return;
  busy = true;
  s.started = true;
  try {
    await load(s, s.height ? s.height + 1 : 0);
    s.error = '';
  } catch (e) {
    s.error = e.message;
  } finally {
    busy = false;
    tick(true);
  }
}

/** Fuer das Konto: {ready, balance (BigInt), status} */
export function summary(chain) {
  const s = state(chain);
  if (!s) return null;
  const free = [...s.coins.values()].filter((c) => !c.spent);
  const balance = free.reduce((x, c) => x + c.value, 0n);
  const ready = s.height > 0 && !busy;
  const status = s.error ? s.error
    : !s.started || (busy && !s.height) ? `Scanning the MWEB index here in this browser … ${s.scanned.toLocaleString('en-US')} outputs checked`
      : `Scanned ${s.scanned.toLocaleString('en-US')} MWEB outputs up to block ${s.height.toLocaleString('en-US')} here in this browser, with your scan key.`;
  return { ready, balance, coins: free.length, status, error: !!s.error };
}

function when(s, h) {
  const t = s.times.get(h);
  return t ? new Date(t * 1000).toLocaleString() : '';
}

/** Mitte: eigene unverbrauchte Coins, darunter die History je Block */
export function coinsHtml(chain, unit) {
  const s = state(chain);
  const e = X.esc;
  if (!s) return '<p class="muted">Unlock first (in the account on the left).</p>';
  if (!s.height) return `<p class="muted">${e(summary(chain).status)}</p>`;
  const coins = [...s.coins.values()];
  const free = coins.filter((c) => !c.spent).sort((x, y) => y.height - x.height);
  const list = free.length ? `<div class="list log">${free.map((c) => `<div class="li"><div><b>Coin</b><div class="muted small"><span class="mono">Block ${e(c.height.toLocaleString('en-US'))}</span> · <span class="mono">${e(c.id.slice(0, 16))}…</span></div></div>
    <div class="amt pos">${amount(c.value)} <small>${e(unit)}</small></div></div>`).join('')}</div>`
    : '<div class="empty"><p>No MWEB coins yet.</p><p class="muted">Share your MWEB address (right, Receive).</p></div>';
  const by = new Map();
  const at = (h) => { if (!by.has(h)) by.set(h, { h, inV: 0n, outV: 0n, ins: 0, outs: 0, pegin: false }); return by.get(h); };
  for (const c of coins) {
    const x = at(c.height); x.inV += c.value; x.ins++; if (c.index === 1) x.pegin = true;
    if (c.spent) { const y = at(c.spent); y.outV += c.value; y.outs++; }
  }
  const hist = [...by.values()].sort((x, y) => y.h - x.h).map((x) => {
    const net = x.inV - x.outV;
    const what = x.pegin ? 'Peg-in' : net >= 0n ? (x.outs ? 'Received (and spent)' : 'Received') : 'Sent (incl. fee)';
    const parts = [x.ins ? `${x.ins} coin${x.ins > 1 ? 's' : ''} in` : '', x.outs ? `${x.outs} coin${x.outs > 1 ? 's' : ''} spent` : ''].filter(Boolean).join(' · ');
    return `<div class="li"><div><b>${e(what)}</b><div class="muted small"><span class="mono">Block ${e(x.h.toLocaleString('en-US'))}</span>${when(s, x.h) ? ` · ${e(when(s, x.h))}` : ''}${parts ? ` · ${parts}` : ''}</div></div>
      <div class="amt ${net >= 0n ? 'pos' : 'neg'}">${net >= 0n ? '+' : ''}${amount(net)} <small>${e(unit)}</small></div></div>`;
  }).join('');
  return `${list}<h3>History</h3>${hist ? `<div class="list log">${hist}</div>` : '<p class="muted">Nothing yet.</p>'}`;
}
