// MWEB im Wallet (Nutzer 2026-12-21): auf tLTC ein vierter Adresstyp neben Legacy, Nested SegWit und Native SegWit.
// Die Box gibt jedem denselben ganzen MWEB-Index (/api/mweb), diese Seite scannt ihn hier mit dem Scan-Key – Scan- und
// Spend-Key verlassen den Browser nie (der Spend-Key wird nicht einmal behalten). Konto, Coins (mit vollstaendiger
// History) und Receive zeigt app.js mit den Funktionen hier.
// Senden (Nutzer 2026-12-21, Plan /state/log/mweb-senden-plan-2026-12-21.md): MWEB -> MWEB und Peg-out baut und signiert
// diese Seite ganz (mwebtx.js, Range-Proofs und Signaturen mit secp256k1-zkp aus Litecoin als WebAssembly), die Box gibt
// sie nur weiter (/api/mwebsend); fuer einen Peg-in baut die Seite den MWEB-Teil, die Box den normalen Teil (/api/chainpay
// mit pegin). Gebuehr wie Litecoin: Satz x (100 vByte je MWEB-Gewicht + Bytes der Peg-out-Ausgaenge). Was gesendet ist,
// steht als "ausstehend" da, bis der Block es zeigt; haengt es, gibt "Release these coins" seine Coins wieder frei.
// Stand (Nutzer 2026-12-21): nach jedem Scan VERSCHLUESSELT nur in diesem Browser (AES-GCM, Schluessel aus dem Scan-Key,
// also aus den 12 Woertern; ohne Entsperren unlesbar), die Box speichert nichts. Beim naechsten Mal nur die neuen
// Bloecke; stimmt der Block-Hash des gespeicherten Stands nicht mehr (Reorg), alles weg und der ganze Index neu. Der
// erste Scan nimmt immer den ganzen Index ab Block 0, die Box gibt jedem dasselbe. Er dauert, darum startet ihn nur der Nutzer
// ("Scan now"); was danach dazukommt, liest die Seite von selbst, auf jeder Kette (Paket 5).
import * as M from './mwebcore.js?v=5';
import * as C from './crypto.js?v=18';
import * as T from './mwebtx.js?v=4';
import * as Z from './mwebzkp.js?v=1';
import * as K from './kit.js?v=6';

let X = null;
/** helpers: {api, esc, acct, top, changed, found, settled, came} – acct(): der offene Account; top(): die hoechste Nummer dieses
 *  Wallets; changed(kette): was die Seite von MWEB zeigt, neu zeichnen; found(kette, nummer): bis zu welchem Account der Scan Coins
 *  fand (Wiederfinden auf einem neuen Geraet); settled(kette, txid, hoehe): eine eigene Sendung steht im Block; came(kette, coins):
 *  Coins von jemand anderem sind angekommen */
export function setup(helpers) { X = helpers; }

/** Ketten mit MWEB-Index auf dieser Box: tLTC, seit 2026-12-22 auch LTC main (Nutzer, Plan mweb-ltcmain-plan-2026-12-22.md) */
export const CHAINS = ['ltctest', 'ltc'];
/** Unteradressen, die gescannt werden: 0 Wechselgeld, 1 Peg-in, ab 2 Empfang (wie Litecoin Core) */
const LOOK = 100;
const RECEIVE = 2;
const REC = 157;
// Accounts (Nutzer 2026-12-27): ein Scan fuer das ganze Wallet, getrennt wird nach der Unteradresse eines Coins. Account 1
// empfaengt auf 2 und bekommt sein Wechselgeld auf 0, wie bisher; Account 2, 3 … auf 3, 4 … beides auf derselben. Was zu keinem
// angelegten Account gehoert, steht bei Account 1: so geht nie etwas verloren
const slotOf = (n) => RECEIVE + n, changeOf = (n) => (n ? slotOf(n) : 0);
const ownerOf = (index) => { const n = index - RECEIVE; return n > 0 && n <= X.top() ? n : 0; };
const at = (n) => (c) => ownerOf(c.index) === n;
const nNow = () => X.acct()?.n || 0;
/** Pfad-Nummern, die auf MWEB noch gefunden werden */
export const LAST = LOOK - RECEIVE - 1;

// Je Kette ein Stand: {words, chain, keys, a, addrs: Map Nummer -> Adresse, height, hash, tip, coins: Map id -> coin, inputs: [Uint8Array],
// times, scanned, error, saved, pending: [], restored: null = noch nicht nachgesehen, wanted: "Scan now" gedrueckt, going: laufender Scan}
const states = new Map();
let one = null;     // {words, keys, subs}: Schluessel und Unteradressen des Wallets, fuer alle Ketten dieselben

/** Betrag in Satoshi (BigInt) als Zahl mit 8 Stellen */
export const amount = (v) => {
  const neg = v < 0n, a = neg ? -v : v;
  return `${neg ? '−' : ''}${a / 100000000n}.${(a % 100000000n).toString().padStart(8, '0')}`;
};

function state(chain) {
  const a = X.acct();
  if (!a) { forget(); return null; }
  if (one?.words !== a.words) { states.clear(); one = { words: a.words, keys: M.keysOf(a.words), subs: null }; }
  if (!states.has(chain)) {
    const a32 = M._t.b32(one.keys.a);
    states.set(chain, { words: a.words, chain, keys: one.keys, a: one.keys.a, addrs: new Map(), height: 0, hash: null, tip: 0, coins: new Map(), inputs: [], times: new Map(), scanned: 0, error: '', saved: false, pending: [],
      slot: `arcade-mweb:${chain}:${C.bytesToHex(C.sha256(C.concatBytes(TXT.encode('arcade-mweb-slot'), a32)).subarray(0, 8))}`,
      key: C.sha256(C.concatBytes(TXT.encode('arcade-mweb-state'), a32)), restored: null, wanted: false, going: null });
  }
  return states.get(chain);
}
/** Der Stand, falls es ihn schon gibt: rechnet nichts und haelt so auch beim ersten Zeichnen nicht auf */
const there = (chain) => (one && one.words === X?.acct()?.words && states.get(chain)) || null;

// ------------------------------------------------------------------ Stand: verschluesselt in diesem Browser
const TXT = new TextEncoder();
function reset(s) {
  s.height = 0; s.hash = null; s.coins = new Map(); s.inputs = []; s.times = new Map(); s.scanned = 0; s.saved = false; s.pending = [];
}
async function aes(s) { return crypto.subtle.importKey('raw', s.key, 'AES-GCM', false, ['encrypt', 'decrypt']); }
async function save(s) {
  const used = new Set();
  for (const c of s.coins.values()) { used.add(c.height); if (c.spent) used.add(c.spent); }
  // v 2 (Senden): Coins mit Commitment, Ke, Ko; die ausstehenden Sendungen
  const plain = JSON.stringify({ v: 2, chain: s.chain, height: s.height, hash: s.hash, scanned: s.scanned,
    coins: [...s.coins.values()].map((c) => ({ ...c, value: c.value.toString() })), times: [...used].filter((h) => s.times.has(h)).map((h) => [h, s.times.get(h)]),
    pending: s.pending });
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, await aes(s), TXT.encode(plain)));
  try { localStorage.setItem(s.slot, C.bytesToHex(iv) + C.bytesToHex(ct)); s.saved = true; } catch { s.saved = false; }
}
async function restore(s) {
  let raw = null;
  try { raw = localStorage.getItem(s.slot); } catch { /* kein Speicher */ }
  if (!raw || raw.length < 26) return false;
  try {
    const b = C.hexToBytes(raw);
    const pt = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: b.subarray(0, 12) }, await aes(s), b.subarray(12));
    const j = JSON.parse(new TextDecoder().decode(pt));
    // ein Stand von vor dem Senden (v 1) hat die Coins ohne Commitment/Ke/Ko: einmal alles neu scannen
    if (j.v !== 2 || j.chain !== s.chain || !j.hash) return false;
    s.height = j.height; s.hash = j.hash; s.scanned = j.scanned || 0; s.saved = true;
    s.coins = new Map(j.coins.map((c) => [c.id, { ...c, value: BigInt(c.value) }]));
    s.times = new Map(j.times);
    s.pending = j.pending || [];
    return true;
  } catch { return false; }
}
function drop(s) { try { localStorage.removeItem(s.slot); } catch { /* egal */ } }
/** Beim Sperren, Abmelden und beim Wechsel des Wallets: der Scan-Key bleibt nicht im Speicher */
export function forget() { states.clear(); one = null; }

const addrAt = (s, n) => { if (!s.addrs.has(n)) s.addrs.set(n, addressFor(s.keys, s.chain, n)); return s.addrs.get(n); };
const addressFor = (keys, chain, n) => M.addressOf(M.subaddress(keys, slotOf(n)), HRP[chain]);
/** Die MWEB-Empfangsadresse (tmweb1…) des offenen oder des genannten Accounts, null solange gesperrt */
export function address(chain, n = nNow()) { const s = state(chain); return s && addrAt(s, n); }
/** Dasselbe fuer ein anderes Wallet dieses Browsers (Empfaenger-Vorschlaege) */
export const addressIn = (words, chain, n) => addressFor(M.keysOf(words), chain, n);

function b64bytes(s) {
  const bin = atob(s);
  const o = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) o[i] = bin.charCodeAt(i);
  return o;
}

/** Die Spend-Pubkeys der eigenen Unteradressen: erst gerechnet, wenn es etwas zu scannen gibt, und in kleinen Stuecken, damit
 *  die Seite dabei nicht stehen bleibt (Ladezeiten, Nutzer 2026-12-26) */
async function subsOf(s) {
  const w = one;
  if (w?.subs) return w.subs;
  const out = [];
  for (let i = 0; i < LOOK; i++) {
    if (i % 10 === 0) await new Promise((r) => setTimeout(r, 0));
    out.push([C.bytesToHex(M.spendKey(s.keys, i).toBytes(true)), i]);
  }
  if (w && w === one) w.subs = out;
  return out;
}

/** Worker fuer den Scan (je Kern einer, hoechstens 8) */
function pool(a, subs) {
  const n = Math.max(1, Math.min(8, (navigator.hardwareConcurrency || 2) - 1));
  const ws = [];
  let job = 0;
  const wait = new Map();
  for (let i = 0; i < n; i++) {
    const w = new Worker(new URL('./mwebscan.js?v=5', import.meta.url), { type: 'module' });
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

const PART = 500; // Ausgaenge je Paket an einen Worker
/** Seiten ab Block `from` laden und scannen */
// Fortschritt (Nutzer 2026-12-22): s.run = {base, total} nur waehrend des Laufs. Die Gesamtzahl der Ausgaenge nennt die
// Box jedem gleich (op=status); davon ab geht, was dieser Browser schon geprueft hat. Kommt alles auf einer Seite (neue
// Bloecke), ist die Zahl schon da und es wird nichts extra gefragt
// 'reorg': der gespeicherte Stand liegt nicht mehr auf der besten Kette; 'behind': der Index der Box ist noch nicht so
// weit wie der gespeicherte Stand (z. B. nach einem Neuaufbau) – dann bleibt alles, wie es ist
async function load(s, from) {
  let p = null;
  const jobs = [], fresh = [];
  let after = '', height = s.height, hash = s.hash;
  const base = s.scanned, run = s.run = { base, total: 0 };
  try {
    for (;;) {
      const r = await X.api(`/api/mweb?chain=${s.chain}&op=data&from=${from}&after=${after}`);
      s.tip = r.tip || s.tip;
      if (!after && from > 0) {
        if (r.height < from - 1) return 'behind';
        if (r.prev !== s.hash) return 'reorg';
      }
      height = r.height; hash = r.hash;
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
      if (!after) {
        if (r.next) X.api(`/api/mweb?chain=${s.chain}&op=status`).then((q) => { run.total = Math.max(0, (q.outputs || 0) - base); tick(s.chain); }, () => { /* dann ohne Balken */ });
        else run.total = recs.length;
      }
      if (recs.length && !p) p = pool(s.a, await subsOf(s));
      for (let k = 0; k < recs.length; k += PART) {
        const part = recs.slice(k, k + PART);
        const buf = new Uint8Array(part.length * REC);
        part.forEach((x, j) => buf.set(x, j * REC));
        jobs.push(p.scan(buf, hs.slice(k, k + PART)).then((m) => {
          s.scanned += m.n;
          m.found.forEach((f) => { if (!s.coins.has(f.id)) fresh.push(f.id); s.coins.set(f.id, { ...f, value: BigInt(f.value) }); });
          tick(s.chain);
        }));
      }
      if (!r.next) break;
      after = r.next;
    }
    await Promise.all(jobs);
  } catch (e) {
    s.scanned = base; // abgebrochen: der naechste Lauf prueft dieselben Ausgaenge noch einmal
    throw e;
  } finally {
    s.run = null;
    p?.close();
  }
  s.height = height; s.hash = hash;
  spent(s);
  s.inputs = [];
  if (from > 0) tellCame(s, fresh);
  settle(s);
  return 'ok';
}

/** Ausstehende Sendungen, die der Block jetzt zeigt (ein Eingang ausgegeben oder ein Ausgang gefunden), sind erledigt */
function settle(s) {
  const done = [];
  s.pending = s.pending.filter((p) => {
    const h = p.outs.map((id) => s.coins.get(id)?.height).find(Boolean) || p.ins.map((id) => s.coins.get(id)?.spent).find(Boolean);
    if (h) done.push([p.txid, h]);
    return !h;
  });
  done.forEach(([txid, h]) => X.settled?.(s.chain, txid, h));
}
/** Neue Coins, die jemand anderes geschickt hat: nicht das Wechselgeld (Unteradresse 0; Account 2, 3 … bekommen es auf derselben wie
 *  Zahlungen, darum zaehlt dort nur ein Block, in dem sie nichts ausgegeben haben) und nichts aus einer eigenen Sendung */
function tellCame(s, ids) {
  const own = new Set(s.pending.flatMap((p) => p.outs)), all = [...s.coins.values()];
  const came = ids.filter((id) => !own.has(id)).map((id) => s.coins.get(id)).filter((c) => c.index > 0 && !(ownerOf(c.index) && all.some((x) => x.spent === c.height && ownerOf(x.index) === ownerOf(c.index))));
  if (came.length) X.came?.(s.chain, came.map((c) => ({ n: ownerOf(c.index), id: c.id, sats: Number(c.value), height: c.height, at: (s.times.get(c.height) || 0) * 1000 || Date.now() })));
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

const lately = new Map();   // Kette -> wann zuletzt neu gezeichnet wurde
function tick(chain, force) {
  const t = Date.now();
  if (force || t - (lately.get(chain) || 0) > 500) { lately.set(chain, t); X.changed(chain); }
}

/** Den gemerkten Stand laden und nur die neuen Bloecke lesen. Gibt es keinen, geschieht nichts: den ersten Scan startet nur scan() */
export const follow = (chain) => go(chain);
/** "Scan now": der erste Scan nimmt den ganzen Index. Bricht er ab, setzt der Takt der Seite ihn von selbst fort (follow) */
export function scan(chain) {
  const s = state(chain);
  if (!s) return Promise.resolve();
  s.wanted = true;
  return s.going ? s.going.then(() => (s.height ? null : go(chain))) : go(chain);
}
function go(chain) {
  const s = state(chain);
  if (!s || (s.restored === false && !s.height && !s.wanted)) return Promise.resolve();
  s.going ??= read(s).finally(() => { s.going = null; tick(chain, true); });
  if (s.wanted && !s.height) tick(chain, true);
  return s.going;
}
async function read(s) {
  try {
    if (s.restored === null) s.restored = await restore(s);
    if (!s.height && !s.wanted) return;
    let how = await load(s, s.height ? s.height + 1 : 0);
    if (how === 'reorg') {
      // Nutzer 2026-12-21: bei einem Reorg alles neu, dann kann beim Rueckbau nichts schiefgehen
      drop(s); reset(s); s.restored = false; s.wanted = true;
      how = await load(s, 0);
    }
    if (how === 'ok' && s.hash) await save(s);
    s.error = '';
    if (how === 'ok' && X.acct()?.words === s.words) X.found?.(s.chain, Math.max(0, ...[...s.coins.values()].map((c) => c.index - RECEIVE)));
  } catch (e) {
    s.error = e.message;
  }
}

/** Resync (Nutzer 2026-12-21, Knopf nur bei MWEB): gespeicherten Stand loeschen und den ganzen Index neu scannen */
export async function resync(chain) {
  const s = state(chain);
  if (!s || s.going) return;
  drop(s); reset(s); s.restored = false;
  await scan(chain);
}
/** Laeuft auf dieser Kette gerade ein Scan? */
export const busyNow = (chain) => !!there(chain)?.going;
/** Vor dem Senden: wartet still auf einen laufenden Scan */
export async function scanned(chain) {
  const s = state(chain);
  if (!s) throw new Error('Locked – please unlock first.');
  if (s.restored === null && !s.going) go(chain);
  while (s.going) await s.going;
  if (!s.height) throw new Error(s.error || 'Your MWEB coins have not been read in this browser yet. Press “Scan now” first.');
}

/** Das Guthaben, wenn es hier schon gelesen ist (BigInt), sonst null; rechnet nichts, fuer das Menue der Ketten */
export function balance(chain) {
  const s = there(chain);
  return s?.height ? freeCoins(s).reduce((x, c) => x + c.value, 0n) : null;
}
/** Fuer das Konto: {ready, balance (BigInt), coins, status, progress, error, needs: der erste Scan fehlt noch, asleep: noch nicht nachgesehen} */
export function summary(chain) {
  const s = state(chain);
  if (!s) return null;
  const free = freeCoins(s);
  const ready = s.height > 0, needs = !ready && s.restored === false && !s.wanted;
  const n = (x) => x.toLocaleString('en-US');
  // warum der Index der Box zurueckliegt, weiss die Seite nicht (er wird gebaut, holt auf oder steht): sie sagt, bis wohin das Guthaben gilt (H9)
  const behind = s.tip && s.height + 6 < s.tip ? ` The box's MWEB index is at block ${n(s.height)} of ${n(s.tip)}: your balance is right up to there, newer payments are still missing.` : '';
  // Balken: beim ersten Scan immer, danach nur, wenn die neuen Ausgaenge mehr als ein Paket sind (sonst flackert er nur)
  const total = s.run?.total || 0, done = s.run ? Math.min(total, s.scanned - s.run.base) : 0;
  const progress = total && (!s.height || total > PART) ? { done, total, pct: Math.floor((100 * done) / total) } : null;
  const status = s.error ? s.error
    : needs ? 'Your MWEB coins have not been read in this browser yet.'
    : progress ? `${s.height ? 'Reading new MWEB outputs' : 'Reading the MWEB index'} here in this browser … ${n(done)} of ${n(total)} outputs · ${progress.pct}%`
    : !ready ? (s.scanned ? `Reading the MWEB index here in this browser … ${n(s.scanned)} outputs checked` : 'Loading …')
      : `Read ${n(s.scanned)} MWEB outputs up to block ${n(s.height)} here in this browser, with your scan key.${s.saved ? ' The result is kept encrypted in this browser; next time only new blocks.' : ''}${behind}`;
  return { ready, balance: free.reduce((x, c) => x + c.value, 0n), waits: waiting(s), coins: free.length, status, progress, error: !!s.error, needs, asleep: !ready && s.restored === null };
}

/** Was dem Account `n` mit dem naechsten Block (wieder) gehoert: das Wechselgeld seiner Sendungen und was er sich selbst schickte */
function waiting(s, n = nNow()) {
  return s.pending.reduce((x, p) => {
    const back = p.ins.length && (p.n || 0) === n ? p.ins.reduce((y, id) => y + (s.coins.get(id)?.value || 0n), 0n) - BigInt(p.amount) - BigInt(p.fee) : 0n;
    return x + (back > 0n ? back : 0n) + (p.kind !== 'pegout' && String(p.to).trim().toLowerCase() === addrAt(s, n) ? BigInt(p.amount) : 0n);
  }, 0n);
}
export const waits = (chain) => { const s = state(chain); return s?.height > 0 ? waiting(s) : 0n; };
/** Coins des Accounts `n`, die ausgegeben werden koennen: nicht ausgegeben und nicht in einer ausstehenden Sendung */
function freeCoins(s, n = nNow()) {
  const held = new Set(s.pending.flatMap((p) => p.ins));
  return [...s.coins.values()].filter((c) => !c.spent && !held.has(c.id)).filter(at(n));
}

function when(s, h) {
  const t = s.times.get(h);
  return t ? new Date(t * 1000).toLocaleString() : '';
}

const HANGS = 30 * 60e3;   // so lange wartet eine Sendung hoechstens still
/** Haengende Sendungen: ihre Coins sind so lange gesperrt, "Release" gibt sie wieder frei (`data-release`). '' = es haengt keine */
export function hangingHtml(chain, unit) {
  const s = there(chain), e = X.esc;
  return !s ? '' : s.pending.filter((p) => (p.n || 0) === nNow() && p.ins.length && Date.now() - p.time > HANGS).map((p) => `<div class="hang"><p class="msg wait small">${amount(BigInt(p.amount) + BigInt(p.fee))} ${e(unit)} to ${e(String(p.to).slice(0, 20))}… still waits for its block. If it no longer goes through, release its coins. You can then send them again.</p>
    <div class="row tight"><button type="button" class="alt sm" data-release="${e(p.txid)}">Release these coins</button></div></div>`).join('');
}
/** Eine haengende Sendung loslassen. Kommt sie doch noch in den Block, zeigt es der Scan, und ihre Coins sind weg wie sonst auch */
export async function release(chain, txid) {
  const s = state(chain);
  if (!s) return;
  s.pending = s.pending.filter((p) => p.txid !== txid);
  await save(s);
  tick(chain, true);
}

/** Mitte: eigene unverbrauchte Coins, darunter die History je Block */
export function coinsHtml(chain, unit) {
  const s = state(chain);
  const e = X.esc;
  if (!s) return '<p class="muted">Your wallet is locked. Unlock it to see your MWEB coins.</p>';
  if (!s.height) return `<p class="muted">${e(summary(chain).status)}</p>`;
  const coins = [...s.coins.values()].filter(at(nNow()));
  const free = coins.filter((c) => !c.spent).sort((x, y) => y.height - x.height);
  const list = free.length ? `<div class="list log">${free.map((c) => `<div class="li"><div><b>Coin</b><div class="muted small"><span class="mono">Block ${e(c.height.toLocaleString('en-US'))}</span> · <span class="mono">${e(c.id.slice(0, 16))}…</span></div></div>
    <div class="amt pos">${amount(c.value)} <small>${e(unit)}</small></div></div>`).join('')}</div>`
    : '<div class="empty"><p>No MWEB coins yet.</p><div class="row"><button type="button" class="alt sm" id="mwrecv">Show my MWEB address</button></div></div>';
  const by = new Map();
  const block = (h) => { if (!by.has(h)) by.set(h, { h, inV: 0n, outV: 0n, ins: 0, outs: 0, pegin: false }); return by.get(h); };
  for (const c of coins) {
    const x = block(c.height); x.inV += c.value; x.ins++; if (c.index === 1) x.pegin = true;
    if (c.spent) { const y = block(c.spent); y.outV += c.value; y.outs++; }
  }
  const hist = [...by.values()].sort((x, y) => y.h - x.h).map((x) => {
    const net = x.inV - x.outV;
    const what = x.pegin ? 'Peg-in' : net >= 0n ? (x.outs ? 'Received (and spent)' : 'Received') : 'Sent (incl. fee)';
    const parts = [x.ins ? `${x.ins} coin${x.ins > 1 ? 's' : ''} in` : '', x.outs ? `${x.outs} coin${x.outs > 1 ? 's' : ''} spent` : ''].filter(Boolean).join(' · ');
    return `<div class="li"><div><b>${e(what)}</b><div class="muted small"><span class="mono">Block ${e(x.h.toLocaleString('en-US'))}</span>${when(s, x.h) ? ` · ${e(when(s, x.h))}` : ''}${parts ? ` · ${parts}` : ''}</div></div>
      <div class="amt ${net >= 0n ? 'pos' : 'neg'}">${net >= 0n ? '+' : ''}${amount(net)} <small>${e(unit)}</small></div></div>`;
  }).join('');
  return `${list}<h3>Block by block</h3>${hist ? `<div class="list log">${hist}</div>` : '<p class="muted">Nothing yet.</p>'}`;
}


// ------------------------------------------------------------------ Senden
const show = (v) => amount(v);
const WASM = new URL('./mweb.wasm?v=1', import.meta.url).href;
// Litecoin chainparams: testnet4 tmweb, main ltcmweb - der Schluessel ist der Kettenname dieser Seite (ltc, nicht ltcmain)
export const HRP = { ltctest: 'tmweb', ltc: 'ltcmweb' };

/** Ist `to` eine MWEB-Adresse dieser Kette? */
export const isAddress = (chain, to) => String(to).trim().toLowerCase().startsWith(`${HRP[chain]}1`);

/** Gebuehr wie Litecoin (policy/feerate.cpp GetMWEBAdmissionFee + GetTransactionWeight): Satz x (100 vByte je Gewicht
 *  + Bytes der Peg-out-Ausgaenge), aufgerundet; bei 1 sat/vByte genau 100 sat je Gewicht (BASE_MWEB_FEE) */
export function feeOf(rate, nOutputs, pegoutScripts = []) {
  const vb = 100 * T.weight(nOutputs, pegoutScripts) + pegoutScripts.reduce((x, sc) => x + 8 + (sc.length < 0xfd ? 1 : 3) + sc.length, 0);
  return BigInt(Math.ceil(vb * rate));
}

/** Plan einer Sendung aus MWEB: Coins des Accounts `n` (groesste zuerst), Gebuehr, Wechselgeld. to: MWEB-Adresse oder Skript (Peg-out) */
export function plan(chain, { n = nNow(), pegout, amount, all, rate }) {
  const s = state(chain);
  if (!s || !s.height) throw new Error('Your MWEB coins have not been read in this browser yet. Press “Scan now” first.');
  const coins = freeCoins(s, n).sort((x, y) => (y.value > x.value ? 1 : y.value < x.value ? -1 : 0));
  if (coins.some((c) => !c.commit)) throw new Error('Your MWEB coins were scanned before sending existed – please press Resync once.');
  const scripts = pegout ? [pegout] : [];
  // Ausgaenge: an den Empfaenger (nicht beim Peg-out: der geht ueber den Kernel) und Wechselgeld
  const outsWith = (change) => (pegout ? 0 : 1) + (change ? 1 : 0);
  const use = [];
  let total = 0n;
  if (all) {
    for (const c of coins) { use.push(c); total += c.value; }
    const fee = feeOf(rate, outsWith(false), scripts);
    if (!use.length || total <= fee) throw new Error('Too little on MWEB to send anything after the fee.');
    return { n, coins: use, amount: total - fee, fee, change: 0n, total };
  }
  for (const c of coins) {
    use.push(c); total += c.value;
    const fee = feeOf(rate, outsWith(true), scripts);
    if (total === amount + feeOf(rate, outsWith(false), scripts)) return { n, coins: use, amount, fee: total - amount, change: 0n, total };
    if (total > amount + fee) return { n, coins: use, amount, fee, change: total - amount - fee, total };
  }
  throw new Error(`Not enough on MWEB: ${show(amount + feeOf(rate, outsWith(true), scripts))} needed with the fee.`);
}

let wasmReady = null;
const ready = () => (wasmReady ||= Z.load(WASM));

/** Die eigenen Schluessel zum Signieren: nur fuer diese eine Sendung, danach vergessen */
function keysNow() {
  const a = X.acct();
  if (!a) throw new Error('Locked – please unlock first.');
  return T.secretsOf(a.words);
}

/** MWEB -> MWEB (to = MWEB-Adresse) oder Peg-out (pegout = Skript Uint8Array): bauen, pruefen, senden, ausstehend merken.
 *  `log`: was in der Activity steht (kit.js sendTx) */
export async function send(chain, { to, pegout, p, note = null, log = null }) {
  const s = state(chain), keys = keysNow(), own = s.keys;
  await ready();
  const outs = [];
  if (!pegout) outs.push({ to: T.parseAddress(to, HRP[chain]), value: p.amount });
  if (p.change > 0n) outs.push({ to: M.subaddress(own, changeOf(p.n)), value: p.change });
  const tx = T.build({ keys, coins: p.coins, outs, fee: p.fee, pegouts: pegout ? [{ value: p.amount, script: pegout }] : [] });
  T.verify(tx.mweb);
  const hex = C.bytesToHex(T.mwebOnlyTx(tx.wrapped)), txid = T.mwebTxid(tx.mweb);
  // ihre Coins gelten als unterwegs, auch wenn nicht sicher ist, ob sie hinausging: sonst naehme die naechste sie noch einmal.
  // Findet der Scan sie im Block, ist der Eintrag weg; "Resync" raeumt ihn sonst auch weg
  const waits = async () => {
    s.pending.push({ txid, n: p.n, kind: pegout ? 'pegout' : 'mweb', to, amount: p.amount.toString(), fee: p.fee.toString(), time: Date.now(),
      ins: p.coins.map((c) => c.id), outs: tx.outputs.map((o) => C.bytesToHex(o.id)) });
    await save(s);
    tick(chain, true);
  };
  let r;
  // `sure` false: nach ihrem Block kennt der Knoten eine reine MWEB-Transaktion nicht mehr mit Nummer
  try { r = await K.sendTx('/api/mwebsend', { chain, hex }, { chain, txid, sure: false, note, log }); } catch (err) { if (err.unsure) await waits(); throw err; }
  await waits();
  return r;
}

/** Die MWEB-Gebuehr eines Peg-in. Darin die 41 vByte, die Litecoin je Peg-in zaehlt (GetTransactionWeight 164 Gewicht; Nutzer
 *  2026-12-22: in die MWEB-Gebuehr statt in den normalen Teil) */
export const peginFee = (rate) => BigInt(Math.ceil((100 * T.weight(1) + 41) * rate));
/** Peg-in: der MWEB-Teil. Auf MWEB kommt genau `amount` an (Nutzer 2026-12-21: die MWEB-Gebuehr kommt oben drauf);
 *  der Kernel hat pegin = amount + MWEB-Gebuehr, die normale Transaktion baut die Box mit OP_9 <Kernel-ID> ueber pegin */
export async function peginPart(chain, to, amount, rate) {
  const keys = keysNow();
  await ready();
  if (amount <= 0n) throw new Error('Please enter an amount for the peg-in.');
  const fee = peginFee(rate);
  const pegin = amount + fee;
  const tx = T.build({ keys, coins: [], outs: [{ to: T.parseAddress(to, HRP[chain]), value: amount }], fee, pegin });
  T.verify(tx.mweb);
  return { wrapped: tx.wrapped, kernel: C.bytesToHex(tx.kernel.id), fee, pegin, arrives: amount, outs: tx.outputs.map((o) => C.bytesToHex(o.id)) };
}

/** Die signierte normale Transaktion (hex) mit dem MWEB-Teil */
export const attach = (hex, part) => C.bytesToHex(T.attachMweb(hex, part.wrapped));

/** Ein Peg-in an eine eigene MWEB-Adresse: ausstehend bei dem Account, der ihn bekommt, bis der Scan den Ausgang findet */
export async function peginSent(chain, to, part, txid, amountIn) {
  const s = state(chain), addr = to.trim().toLowerCase();
  let n = s ? X.top() : -1;
  while (n >= 0 && addrAt(s, n) !== addr) n--;
  if (n < 0) return;
  s.pending.push({ txid, n, kind: 'pegin', to, amount: part.arrives.toString(), fee: '0', time: Date.now(), ins: [], outs: part.outs, from: amountIn?.toString() });
  if (s.height) await save(s);   // noch nie gescannt: gemerkt wird es erst mit dem ersten Scan, der findet den Ausgang ohnehin
  tick(chain, true);
}
