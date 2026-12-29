// Gemeinsame Bausteine der Nutzer-Seite (Paket 2, Nutzer 2026-12-26). Jeder Reiter benutzt dieselben:
//   num, read, sats, numLine   getippte Zahlen: "5,000" wird nie still zu 5
//   about, blocks, nextBlock   wie lange etwas dauert: neben jeder Zahl von Bloecken steht die Zeit (Paket 5)
//   clock                      wann etwas war oder ist, als Uhrzeit: heute, gestern, sonst mit Datum (Paket 7)
//   level, feeField, arrival   Netzgebuehr: vorbelegt ist der Vorschlag fuer den naechsten Block, aendern kann sie der Nutzer immer
//   feeLine                    dieselbe Gebuehr als eine Zeile, das Feld erst nach "change" (Paket 5)
//   begin                      was gerade laeuft: steht im Kopf, der Browser fragt beim Schliessen, das Handy bleibt wach
//   say                        Saetze statt roher Fehlertexte
//   card                       die eine Bestaetigungs-Karte (echtes Geld: rot, Tastatur auf "Cancel"; Technisches unter "Details")
//   txidOf, sendTx             senden; reisst die Verbindung ab, nachsehen statt noch einmal senden. Jede steht vorher in der Activity
//   safe, marks                Merker je Konto im Browser, verschluesselt mit einem Schluessel aus den 12 Woertern
//   renew, remember, clear     eine Ansicht still neu zeichnen: Getipptes bleibt, getauscht wird nur, was sich geaendert hat
//   picType, dataUrl, bytes    Bilder aus Nachrichten und Profilen: nur echte, nur als data: (CSP)
//   watchVersion               "A new version is ready"
import { bytesToHex, hexToBytes, sha256 } from './crypto.js?v=17';

let X = null;   // Helfer aus app.js: api, esc, chain(net) -> {name, unit, testnet} oder null, live(id, Meldung oder null), full() (Speicher voll), mine(Adresse) -> eigener Account oder leer,
// marked(): ein anderer Tab hat Merker geaendert (Gelesenes, Ausgeblendete),
// log {start, sent, failed, unsure, own} -> die Activity (activity.js)
export function setup(x) { X = x; }
const e = (v) => X.esc(v);

// ------------------------------------------------------------------ Zahlen
/** Eine Zahl zum Lesen: Tausender durch schmale Luecken, damit "5 000" und "5" in jeder Sprache eindeutig sind */
export function fmt(v) {
  const [a, b = ''] = String(v).split('.'), z = b.replace(/0+$/, '');
  return a.replace(/\B(?=(\d{3})+(?!\d))/g, '\u202f') + (z ? `.${z}` : '');
}

/** Was jemand getippt hat: {v} mit Punkt als Dezimalzeichen, {empty}, {bad} oder {doubt: [klein, gross]}.
 *  Das Komma ist in "0,5" ein Dezimalzeichen und in "1,234.56" trennt es Tausender; "5,000" kann beides heissen. */
export function num(text) {
  const s = String(text ?? '').trim().replace(/[\s\u00a0\u202f'’_]/g, '');
  if (!s) return { empty: true };
  if (!/^[\d.,]+$/.test(s) || !/\d/.test(s)) return { bad: true };
  const good = (a, b = '') => ({ v: `${a.replace(/^0+(?=\d)/, '') || '0'}${b ? `.${b}` : ''}` });
  const triples = (t, sep) => t.split(sep).every((g, i) => (i ? /^\d{3}$/ : /^[1-9]\d{0,2}$/).test(g));
  const hasDot = s.includes('.'), hasComma = s.includes(',');
  if (!hasDot && !hasComma) return good(s);
  if (hasDot && hasComma) {   // das letzte ist das Dezimalzeichen, das andere trennt Tausender
    const d = s.lastIndexOf('.') > s.lastIndexOf(',') ? '.' : ',', g = d === '.' ? ',' : '.', p = s.split(d);
    return p.length === 2 && triples(p[0], g) ? good(p[0].split(g).join(''), p[1]) : { bad: true };
  }
  const c = hasDot ? '.' : ',', p = s.split(c);
  if (p.length > 2) return triples(s, c) ? good(p.join('')) : { bad: true };
  if (c === ',' && triples(s, ',')) return { doubt: [good(p[0], p[1].replace(/0+$/, '')).v, p.join('')] };
  return good(p[0], p[1]);
}

/** Der Wert eines Feldes (oder Textes) mit Punkt, leer -> ''. Im Zweifel und wenn es keine Zahl ist: ein Fehler mit Satz */
export function read(input) {
  const raw = String((typeof input === 'string' ? input : input?.value) ?? '').trim(), n = num(raw);
  if (n.empty) return '';
  if (n.doubt) throw new Error(`“${raw}” can mean ${fmt(n.doubt[0])} or ${fmt(n.doubt[1])}. Please pick one below the field.`);
  if (n.bad) throw new Error(`“${raw}” is not a number.`);
  return n.v;
}

/** Ein Satz als HTML; nennt er den Weg "(Wallet → First steps)", fuehrt dorthin ein Link */
export const way = (text) => e(text).replace(' (Wallet → First steps).', '. <a href="#wallet">Open your wallet</a>');

/** Ein Betrag in der kleinsten Einheit (BigInt), auf 8 Nachkommastellen genau */
export function sats(input, empty = 'Please enter an amount.') {
  const v = read(input);
  if (v === '') throw new Error(empty);
  const [a, b = ''] = v.split('.');
  if (b.replace(/0+$/, '').length > 8) throw new Error('At most 8 decimal places.');
  return BigInt(a) * 100000000n + BigInt((b + '00000000').slice(0, 8));
}

/** Einen Wert ins Feld setzen, so dass alles darunter mitzieht */
export function put(input, v) { input.value = v; input.dispatchEvent(new Event('input', { bubbles: true })); }

/** Unter dem Feld steht, was die Seite liest: "= 5 DOGE". Im Zweifel zwei Knoepfe. `unit`: Text oder Funktion;
 *  `quiet`: nur im Zweifel etwas zeigen */
export function numLine(input, unit = '', { quiet = false } = {}) {
  if (!input || input.dataset.numline) return;
  input.dataset.numline = '1';
  const p = document.createElement('p');
  p.className = `numline small${quiet ? ' quiet' : ''}`;
  p.setAttribute('aria-live', 'polite');
  (input.closest('.inrow') || input).after(p);
  const u = () => { const t = typeof unit === 'function' ? unit() : unit; return t ? ` ${t}` : ''; };
  const show = () => {
    if (input.disabled) { p.textContent = ''; p.classList.remove('bad'); return; }   // "All": kein Zahlenfeld
    const n = num(input.value);
    p.classList.toggle('bad', !!(n.bad || n.doubt));
    if (n.doubt) {
      p.innerHTML = `Do you mean <button type="button" class="link">${e(fmt(n.doubt[0]))}</button> or <button type="button" class="link">${e(fmt(n.doubt[1]))}</button>?`;
      p.querySelectorAll('button').forEach((b, i) => { b.onclick = () => { put(input, n.doubt[i]); input.focus(); }; });
    } else p.textContent = n.bad ? 'That is not a number.' : n.empty || quiet ? '' : `= ${fmt(n.v)}${u()}`;
  };
  input.addEventListener('input', show);
  show();
}

// ------------------------------------------------------------------ Zeit (Paket 5)
/** Sekunden, grob gesagt: "15 s", "2 min", "1 h 40 min", "14 h", "3 days" */
export function about(secs) {
  const s = Math.max(0, Number(secs) || 0), m = Math.round(s / 60);
  if (s < 50) return `${Math.max(5, Math.round(s / 5) * 5)} s`;
  if (m < 60) return `${m} min`;
  const five = Math.round(m / 5) * 5, h = Math.floor(five / 60);
  if (h < 10) return `${h} h${five % 60 ? ` ${five % 60} min` : ''}`;
  return m < 2880 ? `${Math.round(m / 60)} h` : `${Math.round(m / 1440)} days`;
}
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
/** Unixzeit -> "14:32", "yesterday 21:05", "03:10 tomorrow", "Dec 24, 18:02", in einem anderen Jahr mit Jahr. `brief`: an einem anderen Tag nur der Tag */
export function clock(t, brief = false) {
  const d = new Date(t * 1000), now = new Date(), two = (n) => String(n).padStart(2, '0'), at = `${two(d.getHours())}:${two(d.getMinutes())}`;
  const day = (x) => Date.UTC(x.getFullYear(), x.getMonth(), x.getDate()) / 86400e3, off = day(now) - day(d);
  if (!off) return at;
  const word = off === 1 ? 'yesterday' : off === -1 ? 'tomorrow' : `${MONTHS[d.getMonth()]} ${d.getDate()}${d.getFullYear() === now.getFullYear() ? '' : `, ${d.getFullYear()}`}`;
  return brief ? word : off === -1 ? `${at} ${word}` : `${word}${off === 1 ? '' : ','} ${at}`;
}
/** So lange dauert ein Block dieser Kette gerade (Sekunden, von der Box gemessen); 0: nicht bekannt */
export const pace = (chain) => levels.get(chain)?.pace || X.chain(chain)?.pace || 0;
const soon = (secs) => `next block${secs ? `, about ${about(secs)}` : ''}`;
/** "next block, about 2 min" */
export const nextBlock = (chain) => soon(pace(chain));
/** "42 blocks, about 1 h 40 min" */
export const blocks = (n, chain) => `${fmt(n)} block${Number(n) === 1 ? '' : 's'}${pace(chain) ? `, about ${about(n * pace(chain))}` : ''}`;

// ------------------------------------------------------------------ Netzgebuehr (Nutzer 2026-12-26)
// Ueberall steht der Vorschlag fuer den naechsten Block im Feld; wer etwas Eigenes eintraegt, behaelt es.
const levels = new Map();   // Kette -> letzte Antwort
const fields = new Set();   // die Gebuehrenfelder, die gerade zu sehen sind
const LOW = 'Below the suggestion: this can take hours or days. You cannot speed it up later, and your change waits too.';

/** {min, start, suggest, note} einer Kette; `start` ist die Vorbelegung: der Vorschlag, mindestens das Minimum der Kette. Ohne
 *  `suggest` weiss gerade niemand, was der naechste Block nimmt: dann steht das Minimum im Feld, und die Seite verspricht nichts */
export async function level(chain) {
  const h = await X.api(`/api/feehint?chain=${encodeURIComponent(chain)}`);
  const min = h.min || 1, lv = { ...h, min, start: Math.max(h.suggest || 0, min) };
  levels.set(chain, lv);
  return lv;
}
export const lastLevel = (chain) => levels.get(chain) || null;

/** Ist dieser Satz eine Gebuehr, die man nehmen kann? -> Zahl, sonst ein Fehler mit Satz */
export function rateIn(input, lv) {
  const v = read(input), r = v === '' ? lv?.start : Number(v);
  if (!r) throw new Error('Please enter a network fee in sat/vByte, for example 1.');
  if ((v.split('.')[1] || '').length > 3) throw new Error('The network fee can have at most 3 decimal places.');
  if (lv && r < lv.min) throw new Error(`The network fee must be at least ${lv.min} sat/vByte here.`);
  return r;
}
/** Was nach dem Senden gesagt wird: nur wer den Vorschlag zahlt, bekommt den naechsten Block versprochen */
export const arrival = (rate, lv, it = 'It arrives') => (lv && rate < lv.start ? 'The fee is below the suggestion, so it can take hours or days.' : blind(lv) ? `${it} as soon as a block takes it.` : `${it} with the next block${lv.pace ? `, in about ${about(lv.pace)}` : ''}.`);
const blind = (lv) => !lv || lv.suggest === undefined || lv.suggest === null;
const hintText = (lv) => (blind(lv) ? `At least ${lv.min} sat/vByte. There is no suggestion for the next block right now${lv.note ? `: ${lv.note.replace(/\.$/, '')}` : ''}.`
  : `At least ${lv.min} sat/vByte${lv.start > lv.min ? `, suggested for the next block: ${lv.start}` : ', which is also the suggestion for the next block'}.${lv.note ? ` ${lv.note}` : ''}`);

/** Die Gebuehr eines Vorgangs: was der Nutzer gewaehlt hat, sonst der Vorschlag fuer den naechsten Block (D11). Sie steht danach in
 *  `fee`: {rate, level, own}; `fee` geht durch alle Schritte eines Vorgangs, so gilt eine Aenderung auch fuer die uebrigen */
export async function feeFor(chain, fee) {
  const lv = await level(chain).catch(() => lastLevel(chain));
  fee.rate ||= lv?.start || (chain === 'kot' ? 10 : 1);
  if (lv && fee.rate < lv.min) throw new Error(`The network fee must be at least ${lv.min} sat/vByte here.`);
  fee.level = lv;
  return fee;
}
/** Die Karte mit aenderbarer Gebuehr: true, null (abgebrochen) oder 'again', wenn sie geaendert wurde: dann neu bauen.
 *  `second`: die Gebuehr auf der anderen Kette, wenn eine Karte zwei Zahlungen bestaetigt (Tausch) */
export async function askFee(fee, ask, second = null) {
  const ok = await ask({ rate: fee.rate, level: fee.level });
  if (!ok) return null;
  if (ok === true) return true;
  if (ok.rate) { fee.rate = ok.rate; fee.own = true; }
  if (ok.second) { second.rate = ok.second; second.own = true; }
  return 'again';
}

/** Ein Gebuehrenfeld: `input`, `hint` (Text darunter), `use` (Knopf "Use suggestion"), `chain`; `own`: der Wert ist vom Nutzer.
 *  -> {rate(): Zahl oder Fehler, show(Stufe), level(), own(): getippter Wert oder ''} */
export function feeField({ input, hint, use = null, chain, changed = null }) {
  let lv = null;
  numLine(input, 'sat/vByte', { quiet: true });
  const paint = () => {
    if (!lv) return;
    const n = num(input.value), r = n.v === undefined ? null : Number(n.v);
    hint.innerHTML = `${e(hintText(lv))}${r !== null && r > 0 && r < lv.start && r >= lv.min ? ` <b class="low">${e(LOW)}</b>` : ''}`;
    use?.classList.toggle('hidden', r === lv.start);
  };
  const auto = () => { input.value = String(lv.start); input.dataset.auto = input.value; input.dispatchEvent(new Event('input')); };
  const f = {
    chain, input,
    show(x) {
      if (!x) { if (!lv) hint.textContent = 'The fee level cannot be read right now. You can enter a fee yourself.'; return; }
      lv = x;
      if (document.activeElement !== input && (!input.value || input.value === input.dataset.auto)) auto();
      paint();
    },
    rate: () => rateIn(input, lv),
    level: () => lv,
    /** das Formular war weggelegt und ist wieder zu sehen: ab jetzt frischt der Takt das Feld wieder auf */
    wake() { if (fields.has(f)) return; fields.add(f); level(chain).then((x) => f.show(x), () => f.show(null)); },
    own: () => (input.value && input.value !== input.dataset.auto ? input.value : ''),
  };
  input.addEventListener('input', () => {
    if (!input.value && lv && document.activeElement !== input) return auto();   // nach dem Senden geleert: wieder der Vorschlag
    paint(); changed?.(f.own());
  });
  if (use) use.onclick = () => { if (lv) auto(); };
  fields.add(f);
  if (levels.has(chain)) f.show(levels.get(chain));
  level(chain).then((x) => f.show(x), () => f.show(null));
  return f;
}
/** Die Gebuehr als eine Zeile (Paket 5): "Fee 0.00000141 tLTC · next block, about 2 min", rechts "change". Dahinter liegt das Feld von
 *  feeField, zu sehen erst nach dem Klick (oder wenn niemand einen Vorschlag kennt). `id`: das Feld; `value`: ein Satz, den der Nutzer
 *  schon gewaehlt hat. -> wie feeField, dazu quote(Text): was die eben gebaute Zahlung wirklich kostet, und open() */
export function feeLine(el, { id, chain, value = '', changed = null }) {
  el.innerHTML = `<p class="feeline small"><span class="feet"></span><button type="button" class="link" aria-expanded="false" aria-controls="${id}box">change</button></p>
    <div class="feeown hidden" id="${id}box"><label for="${id}">Network fee (sat/vByte)</label><div class="inrow"><input id="${id}" inputmode="decimal" autocomplete="off"><button type="button" class="link hidden" id="${id}use">Use suggestion</button></div>
    <p class="muted small feebox" id="${id}hint">Loading the fee level …</p></div>`;
  const q = (s) => el.querySelector(s), btn = q('.feeline button'), input = q(`#${id}`);
  let f = null, cost = '', last = null;
  if (value) input.value = value;
  const paint = () => {
    const lv = f?.level() || lastLevel(chain), r = Number(num(input.value).v), less = lv && r > 0 && r < lv.min, low = lv && r > 0 && r < lv.start;
    q('.feet').innerHTML = `${cost ? `Fee <b>${e(cost)}</b>` : 'Network fee'} <span class="${low ? 'low' : 'muted'}">· ${e(!lv ? 'being read …' : less ? `needs at least ${lv.min} sat/vByte` : low ? 'below the suggestion, can take hours or days' : blind(lv) ? 'no suggestion right now' : soon(lv.pace))}</span>`;
  };
  const open = (on = true) => { q('.feeown').classList.toggle('hidden', !on); btn.textContent = on ? 'close' : 'change'; btn.setAttribute('aria-expanded', String(on)); };
  f = feeField({ input, hint: q(`#${id}hint`), use: q(`#${id}use`), chain, changed: (v) => {
    if (input.value !== last) { last = input.value; cost = ''; changed?.(v); }   // der Takt setzt auch denselben Vorschlag noch einmal ein
    paint();
  } });
  const show = f.show;
  f.show = (x) => { show(x); paint(); if (!x && !f.level()) open(); };
  btn.onclick = () => { const on = q('.feeown').classList.contains('hidden'); open(on); if (on) { input.focus(); input.select(); } };
  paint();
  return Object.assign(f, { open, quote: (t) => { cost = t; paint(); } });
}
/** Der Takt der Seite: alle sichtbaren Gebuehrenfelder auffrischen */
export function freshFees() {
  for (const f of fields) if (!f.input.isConnected) fields.delete(f);
  for (const chain of new Set([...fields].map((f) => f.chain))) {
    level(chain).then((x) => { for (const f of fields) if (f.chain === chain) f.show(x); }, () => {});
  }
}

// ------------------------------------------------------------------ Was gerade laeuft (LW2)
const runs = new Map();   // Nummer -> {text, inner}
let runN = 0, lock = null;
const leaving = (ev) => { ev.preventDefault(); ev.returnValue = true; };
async function stayAwake() {
  if (!runs.size || lock || document.hidden) return;
  try {
    lock = await navigator.wakeLock.request('screen');
    lock.addEventListener('release', () => { lock = null; });
    if (!runs.size) lock.release();
  } catch { lock = null; /* der Browser kann oder will es nicht */ }
}
document.addEventListener('visibilitychange', stayAwake);
/** Was gerade laeuft, in einem Satz; '' wenn nichts laeuft */
export function runningText() {
  const all = [...runs.values()], main = all.filter((r) => !r.inner), l = main.length ? main : all;   // eine Zahlung mitten in einem Kauf ist kein zweiter Vorgang
  return l.length ? `${l.at(-1).text}${l.length > 1 ? ` (and ${l.length - 1} more)` : ''}` : '';
}
function showRuns() {
  if (runs.size) { window.addEventListener('beforeunload', leaving); stayAwake(); } else { window.removeEventListener('beforeunload', leaving); lock?.release().catch(() => {}); }
  X.live('run', runs.size ? { kind: 'wait', text: runningText(), foot: 'Keep this tab open until it is done.' } : null);
}
/** Ein Vorgang beginnt; zurueck kommt die Funktion, die ihn beendet (mit .say(Text) aendert sich, was im Kopf steht).
 *  `inner`: ein Schritt, der meist in einem groesseren Vorgang steckt */
export function begin(text, inner = false) {
  const n = ++runN;
  runs.set(n, { text, inner });
  showRuns();
  const end = () => { if (runs.delete(n)) showRuns(); };
  end.say = (t) => { const r = runs.get(n); if (r && r.text !== t) { r.text = t; showRuns(); } };
  return end;
}
export const running = () => runs.size;

// ------------------------------------------------------------------ Saetze statt roher Fehlertexte (K3, G9, G19)
const NOT_SENT = 'Nothing was sent.';
const SENTENCES = [
  [/min relay fee not met: \d+ < (\d+)/, (m) => `The network fee is too low: this payment needs at least ${m[1]} sat. ${NOT_SENT} Raise the fee and try again.`],
  [/insufficient fee|min relay fee|mempool min fee|\bfee_too_low: /, `The network fee is too low. ${NOT_SENT} Raise the fee and try again.`],
  [/txn-mempool-conflict|\bconflict: a waiting /, `These coins are already in a payment that waits for its block. ${NOT_SENT} Try again after the next block.`],
  [/bad-txns-inputs-missingorspent|missing-inputs|Missing inputs|\bmissing_coin: /, `These coins were spent in the meantime. ${NOT_SENT} Please build the payment again.`],
  [/premature-spend-of-pegout/, `Some of these coins just came out of MWEB and cannot be spent yet. ${NOT_SENT}`],
  [/premature-spend-of-coinbase/, `Some of these coins were mined recently and cannot be spent yet. ${NOT_SENT}`],
  [/too-long-mempool-chain|too many unconfirmed ancestors|too many waiting transactions in a row/, `Too many of your payments wait for the next block. ${NOT_SENT} Try again after it.`],
  [/mempool full|\bpool_full: /, `This arcade cannot take more payments right now. ${NOT_SENT} Please try again in a minute.`],
  [/script-verify-flag-failed|bad-mweb-txn/, `The signature does not fit these coins. ${NOT_SENT}`],
  [/\btx-size\b|bad-txns-oversize/, `This transaction is too large for the network. ${NOT_SENT}`],
  [/^non-final|bad-txns-nonfinal|\bnot_yet_valid: /, `This transaction is not valid yet. ${NOT_SENT} Please try again after the next block.`],
  [/still catching up/, `This arcade is still reading new blocks of this chain. ${NOT_SENT} Please try again in a moment.`],
  [/\b(?:Omni|Ord) is catching up\b/, 'The newest block is still being read. That takes a moment.'],
  [/^not sent \(offer unknown|offer unknown|lock offer unknown/, 'This payment is too old. Please build it again.'],
  [/^this request is (sent|approved|already)/, 'This question is already answered. Look at your coins before you send again.'],
  [/Payment window is less than \d+ blocks/, `This offer leaves less than 10 blocks to pay. That is too risky, so nothing was sent.`],
  [/Minimum accept fee is higher/, 'The seller asks an unusually high fee for this reservation, so nothing was sent.'],
  [/^Not enough free .*? ([\d.]+ \S+) on this address wait for the next block; you can use them after it\.$/, (m) => `${m[1]} on this address still wait for the next block. You can go on after it.`],
  [/^Not enough free (\S+) on \w+: about ([\d.]+)(?: \S+)? needed, ([\d.]+)(?: \S+)? free/, (m) => `Not enough ${m[1]} on this address: about ${m[2]} is needed, ${m[3]} is free. Coins that carry an inscription or runes are never used for fees.`],
  [/^Not enough free (\S+) on \w+(?: \(a mint needs| for (?:this|the fee)|: about )/, (m) => `Not enough ${m[1]} on this address for this and its fee. Coins that carry an inscription or runes are never used for fees.`],
  [/^Error with selected inputs .* has no confirmed (\S+) to pay the fee/, (m) => `There is no confirmed ${m[1]} on this address to pay the fee.`],
  [/^Error choosing inputs .* has no coins/, 'There is no coin on the address with the tokens. This command needs at least one there.'],
  [/^Insufficient funds: \S+ holds ([\d.]+) (\S+), outputs and fee need ([\d.]+)/, (m) => `Not enough ${m[2]} on this address: ${m[3]} is needed, ${m[1]} is free.`],
  [/^Insufficient funds: \S+ holds too little to pay the fee of ([\d.]+ \S+)/, (m) => `Not enough on this address to pay the fee of ${m[1]}.`],
  [/: Sender is frozen for the property/, `The issuer has frozen this token on this address: it cannot be sent. ${NOT_SENT}`],
  [/^.{3,20} would (?:mark this transaction invalid|not book this DEx payment): (.+?)(?: \(code -?\d+\))? – not built\.$/, (m) => `Omnilayer would refuse this: ${m[1]}. ${NOT_SENT}`],
  [/^Sender has insufficient balance \(due to pending/, 'Some of these tokens are still on the way. Please go on after the next block.'],
  [/^Sender has insufficient balance/, 'There are not enough of these tokens on this address.'],
  [/^Another active sell offer from the given address/, 'This address already has an offer on the market, and Omnilayer allows one at a time. Change it or take it back first.'],
  [/^No matching sell offer/, 'This offer is not there any more.'],
  [/^No matching accept order/, 'There is no open reservation for this payment any more. Nothing was sent.'],
  [/mempool is incomplete/i, 'This arcade cannot see all waiting payments right now, so it cannot suggest a fee.'],
  [/^(details missing|coinpub|coinsig|testpub|nonce)\b/, 'Sign-in did not work. Please reload the page and try again.'],
  [/^Failed to fetch$|^NetworkError|^Load failed$/, 'The arcade cannot be reached right now.'],
];
/** Ein Text der Box oder eines Knotens als Satz; was nicht in der Liste steht, bleibt, wie es ist */
export function say(text) {
  const t = String(text ?? '');
  for (const [re, to] of SENTENCES) { const m = re.exec(t); if (m) return typeof to === 'function' ? to(m) : to; }
  return t;
}

// ------------------------------------------------------------------ Die Bestaetigungs-Karte
// Wer bei offener Rueckfrage die Kette oder den Bereich wechselt, hat sie abgebrochen: ohne das wartete ihr Ablauf ewig, und
// solange er lief, frischte die Seite nichts mehr auf (Nutzer 2026-12-26: "wenn er aktiv ist haengt es manchmal")
export function whenGone(d, f) {
  const o = new MutationObserver(() => { if (!d.isConnected) f(); });
  o.observe(document.body, { childList: true, subtree: true });
  return () => o.disconnect();
}
/** Fliesst auf dieser Kette echtes Geld? Was die Box nicht als Testnetz nennt, gilt als echt */
export const isReal = (chain) => !!chain && !X.chain(chain)?.testnet;
let cards = 0;
// Gehoert die Karte zu einem laufenden Vorgang (eine App aus mehreren Zahlungen, ein Kauf, der noch zu bezahlen ist), dann bricht ein
// Wechsel ihn nicht ab: seine Maske ist weg, die Karte steht oben rechts weiter (Nutzer 2026-12-27: was laeuft, bleibt bei dem
// Account, der es angefangen hat). Erst wenn das Wallet zugeht, ist sie abgelehnt (dropCards)
const float = (d) => { const o = document.querySelector('#toasts'); if (o) o.append(d); return !!o; };
export function dropCards() { document.querySelectorAll('.ask').forEach((d) => { d.dataset.drop = '1'; d.remove(); }); }
/** Fragt nach und liefert true, false oder {rate, second}: dann hat der Nutzer eine Gebuehr geaendert, und die Karte muss neu
 *  gebaut werden. `opt`: ein Warnsatz, oder {chain, warn (Satz oder mehrere), fee: {rate, level}, second: {key, rate, level}} – mit `chain` kommt die
 *  rote Karte bei echtem Geld von selbst (C4); mit `fee` laesst sich die Gebuehr in der Zeile "Fee" aendern, mit `second` eine
 *  zweite in der Zeile `key`. `details`: Zeilen, die erst hinter "Details" stehen (Adressen, Groesse, Satz); Warnungen sind immer zu sehen.
 *  `more`: ein Satz dazu, {text, button, act}: der Knopf bricht ab und fuehrt woanders hin (PAE4). `pick`: Zeile, deren Wert sich in der Karte
 *  aendern laesst, {key, open(Zeile, fertig(Wert))}: dann kommt {pick: Wert} zurueck, und es wird neu gebaut (Tausch) */
export function card(box, title, lines, ok = 'Send', opt = '') {
  const o = typeof opt === 'string' ? { warn: opt } : opt || {}, real = isReal(o.chain), id = `ask${++cards}`;
  const warns = [real ? `REAL MONEY on ${X.chain(o.chain)?.name || o.chain}. What is sent cannot be undone – check everything carefully.` : '', ...[].concat(o.warn || [])].filter(Boolean);
  const before = box.querySelector('.ask'), inRun = [...runs.values()].some((r) => !r.inner);
  if (before) { before.dataset.drop = '1'; before.remove(); }
  return new Promise((resolve) => {
    const d = document.createElement('div');
    const fees = [o.fee && { ...o.fee, key: 'Fee', name: 'rate' }, o.second && { ...o.second, name: 'second' }].filter(Boolean).map((f) => ({ ...f, text: lines.find(([k]) => k === f.key)?.[1] || '', brief: !!o.details, open: null }));
    const kv = (rows, main) => `<div class="kv">${rows.map(([k, v]) => `<b>${e(k)}</b><span${main && fees.some((f) => f.key === k) ? ` data-feerow="${e(k)}"` : ''}>${e(X.mine?.(v) ? `${X.mine(v)} (${v})` : v)}</span>`).join('')}</div>`;
    d.className = `ask confirm${warns.length ? ' danger' : ''}`;
    d.setAttribute('role', 'alertdialog');
    d.setAttribute('aria-labelledby', id);
    d.innerHTML = `${warns.map((w) => `<p class="warnline">${e(w)}</p>`).join('')}<p class="askt" role="heading" aria-level="3" id="${id}">${e(title)}</p>${lines.length ? kv(lines, true) : ''}${o.more ? `<p class="small askm">${e(o.more.text)}${o.more.button ? ` <button type="button" class="link" data-more>${e(o.more.button)}</button>` : ''}</p>` : ''}${o.details?.length ? `<details class="askd"><summary>Details</summary>${kv(o.details)}</details>` : ''}
      <div class="row"><button type="button" class="yes">${e(ok)}</button><button type="button" class="alt no">Cancel</button></div>`;
    const loose = !box.isConnected && inRun && float(d);
    if (!loose) box.querySelector('h2') ? box.querySelector('h2').after(d) : box.prepend(d);
    const yes = d.querySelector('.yes'), no = d.querySelector('.no');
    const done = (v) => { shown(); d.remove(); document.removeEventListener('keydown', key); resolve(v); };
    const key = (ev) => { if (ev.key === 'Escape' && (!d.closest('#toasts') || d.contains(document.activeElement))) done(false); };
    const shown = whenGone(d, () => { if (!inRun || d.dataset.drop || !float(d)) done(false); });
    document.addEventListener('keydown', key);
    const other = (f) => f.open && Number(num(f.open.input.value).v) !== f.rate;   // im offenen Gebuehrenfeld steht etwas anderes
    yes.onclick = () => {
      const changed = fees.filter(other), out = {};
      if (!changed.length) return done(true);
      for (const f of changed) try { out[f.name] = rateIn(f.open.input, f.level); } catch (err) { f.open.say(err.message); return; }
      done(out);
    };
    no.onclick = () => done(false);
    if (o.more?.button) d.querySelector('[data-more]').onclick = () => { done(false); o.more.act(); };
    if (o.pick) {
      const at = lines.findIndex(([k]) => k === o.pick.key), row = at < 0 ? null : d.querySelectorAll('.kv')[0].children[2 * at + 1], b = document.createElement('button');
      if (row) { b.type = 'button'; b.className = 'link'; b.textContent = 'change'; b.onclick = () => o.pick.open(row, (v) => done({ pick: v })); row.append(' · ', b); }
    }
    for (const f of fees) feeRow(d.querySelector(`[data-feerow="${f.key}"]`), f, (x) => { f.open = x; }, () => { yes.textContent = fees.some(other) ? 'Update fee' : ok; }, () => yes.click());
    if (loose) return;   // sie kam von selbst: den Fokus nimmt sie niemandem weg
    (real ? no : yes).focus();   // bei echtem Geld schickt die Eingabetaste nichts ab (F7)
    d.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  });
}
function feeRow(row, fee, opened, changed, enter) {
  const lv = fee.level, low = lv && fee.rate < lv.start;
  row.innerHTML = `${e(fee.text)} <span class="muted">·${fee.brief ? '' : ` ${fee.rate} sat/vByte ·`} </span><span class="${low ? 'low' : 'muted'}">${e(low ? 'below the suggestion, can take hours or days' : blind(lv) ? 'no suggestion right now' : soon(lv.pace))}</span> <button type="button" class="link">change</button>`;
  row.querySelector('button').onclick = () => {
    row.innerHTML = `${e(fee.text)}<span class="inrow"><input inputmode="decimal" autocomplete="off" aria-label="Network fee in sat/vByte" value="${fee.rate}"><span class="muted small">sat/vByte</span></span><span class="small muted" data-h>${lv ? e(hintText(lv)) : ''}</span>`;
    const input = row.querySelector('input'), h = row.querySelector('[data-h]');
    numLine(input, 'sat/vByte', { quiet: true });
    opened({ input, say: (t) => { h.textContent = t; h.className = 'small low'; } });
    input.oninput = () => {
      const r = Number(num(input.value).v), below = lv && r > 0 && r < lv.start;
      h.className = `small ${below ? 'low' : 'muted'}`;
      h.textContent = below && r >= lv.min ? LOW : lv ? hintText(lv) : '';
      changed();
    };
    input.onkeydown = (ev) => { if (ev.key === 'Enter') { ev.preventDefault(); enter(); } };
    input.focus(); input.select();
  };
}

// ------------------------------------------------------------------ Senden und nachsehen (PB2)
/** Die Nummer einer fertig signierten Transaktion. `timed`: Kotia traegt hinter der Version die Zeit und kennt kein SegWit */
export function txidOf(hex, timed = false) {
  const b = hexToBytes(hex), twice = (x) => bytesToHex(sha256(sha256(x)).reverse());
  if (timed || b[4] !== 0) return twice(b);
  // SegWit und MWEB: ohne Kennzeichen, Unterschriften und MWEB-Teil gerechnet
  let p = 6;
  const int = () => {
    const f = b[p++], n = f < 0xfd ? 0 : f === 0xfd ? 2 : f === 0xfe ? 4 : 8;
    let v = n ? 0 : f;
    for (let i = 0; i < n; i++) v += b[p + i] * 2 ** (8 * i);
    p += n;
    return v;
  };
  const from = p;
  for (let n = int(); n > 0; n--) { p += 36; const l = int(); p += l + 4; }
  for (let n = int(); n > 0; n--) { p += 8; const l = int(); p += l; }
  return twice(new Uint8Array([...b.slice(0, 4), ...b.slice(from, p), ...b.slice(-4)]));
}
const pause = (ms) => new Promise((ok) => { setTimeout(ok, ms); });
/** Ist diese Transaktion hinausgegangen? true, false (der eigene Knoten kennt sie sicher nicht) oder null (nicht zu sagen) */
export async function wentOut(chain, txid, sure = true) {
  let last = null;
  for (const wait of [0, 2, 3, 5, 10, 15]) {
    await pause(wait * 1000);
    try {
      last = await X.api(`/api/txstate?chain=${encodeURIComponent(chain)}&txid=${txid}`);
      if (last.known) return true;
    } catch { last = null; }
  }
  return last && last.sure && sure ? false : null;
}
/** Eine fertig signierte Transaktion absenden. Sie geht genau einmal hinaus. Kommt keine klare Antwort, sieht die Seite mit der
 *  vorher ausgerechneten Nummer nach und sagt, was daraus wurde. -> Antwort der Box ({txid, …}), bei "nachgesehen" {txid, found}.
 *  `hex`: die Transaktion; `txid`: ihre Nummer, wenn sie schon feststeht (MWEB: `sure` false, denn dort verschwindet eine
 *  Transaktion mit ihrem Block); `note`: wohin der Zwischenstand geschrieben wird; `log`: was in der Activity steht ({kind, text, to,
 *  sats …}, activity.js), false: nichts (Nachrichten). Die Zeile steht, bevor etwas hinausgeht: bricht danach alles ab, sieht sie nach */
export async function sendTx(path, body, { chain, hex = body.hex, txid = '', sure = true, note = null, log = null }) {
  const who = X.who?.();
  if (gate) await gate;
  if (X.who?.() !== who) throw Object.assign(new Error(`${MOVED} ${NOT_SENT}`), { moved: true });   // unterschrieben hat noch das vorige Wallet
  const end = begin('Sending a payment …', true);
  onWay += 1; sendN += 1;
  try {
    let id = txid;
    if (!id) try { id = txidOf(hex, chain === 'kot'); } catch { id = ''; }
    if (log === false) X.log?.own(chain, id);
    const line = log === false || !X.log ? null : await X.log.start({ chain, txid: id, sure, ...log }).catch(() => null);
    const became = (what, ...a) => { if (line) X.log[what](line, ...a); };
    try { const r = await X.api(path, body); became('sent', r?.txid || id); return r; } catch (err) {
      if (!err.unsure || !id) { became('failed', err.message, id); throw err; }
      note?.('The connection broke while sending. Looking whether it went out …');
      end.say('Looking whether a payment went out …');
      const r = await wentOut(chain, id, sure);
      if (r) { became('sent', id); return { txid: id, found: true }; }
      if (r === false) { became('failed', 'Nothing went out.', id); throw Object.assign(new Error('Not sent. Nothing went out, you can try again.'), { txid: id }); }
      became('unsure');
      throw Object.assign(new Error('It is not sure whether this payment went out. Look at your coins before you send again.'), { unsure: true, txid: id });
    }
  } finally { end(); setTimeout(() => { onWay -= 1; }); }   // erst danach: wer sendete, hat sich bis dahin gemerkt, was daraus wurde
}
let onWay = 0, gate = null, sendN = 0;
/** Zaehlt, was dieser Tab absendet: was vorher gebaut wurde, nennt danach vielleicht Coins, die schon vergeben sind */
export const sends = () => sendN;
export const MOVED = 'Another wallet was opened in the meantime.';
/** Ein anderes Wallet oeffnen (`f`). Was unterwegs ist, kommt erst an, und wer es sendete, merkt sich noch im alten Wallet, was daraus
 *  wurde (marks): sonst wuerde ein Teil einer grossen Datei zweimal bezahlt. Bis `f` fertig ist, geht nichts Neues hinaus */
export async function still(f) {
  let open;
  gate = new Promise((ok) => { open = ok; });
  try {
    for (const until = Date.now() + 60e3; onWay; await new Promise((ok) => setTimeout(ok, 50))) if (Date.now() > until) throw new Error('A payment is still on its way. Please try again in a moment.');
    return await f();
  } finally { gate = null; open(); }
}

// ------------------------------------------------------------------ Merker je Konto, verschluesselt (PCD4, PCD6)
const te = new TextEncoder(), td = new TextDecoder();
const b64 = (u) => { let s = ''; for (const x of u) s += String.fromCharCode(x); return btoa(s); };
const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
/** Ein Platz im Browser-Speicher, den mehrere Tabs zugleich benutzen: jede Aenderung liest erst den gespeicherten Stand und
 *  aendert nur ihren Eintrag. Verschluesselt mit AES-256-GCM, Schluessel = SHA-256(`label` + 12 Woerter). `unpack` macht aus
 *  dem Gespeicherten eine Map, `pack` umgekehrt; `changed`: ein anderer Tab hat etwas geaendert; `failed`: Speicher voll. */
export function safe({ prefix, label, unpack = (o) => new Map(Object.entries(o || {})), pack = (m) => Object.fromEntries(m), changed = null, failed = null }) {
  let key = null, slot = '', map = new Map(), work = Promise.resolve(), open = [];
  const load = async (k, s) => {
    const t = localStorage.getItem(s);
    if (!t) return new Map();
    const b = JSON.parse(t);
    return unpack(JSON.parse(td.decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unb64(b.iv) }, k, unb64(b.ct)))));
  };
  const store = async (k, s, m) => {
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const ct = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, k, te.encode(JSON.stringify(pack(m)))));
    localStorage.setItem(s, JSON.stringify({ iv: b64(iv), ct: b64(ct) }));
  };
  const alone = (s, f) => (navigator.locks ? navigator.locks.request(s, f) : f());
  const again = () => {
    const k = key, s = slot;
    work = work.then(async () => {
      const m = await load(k, s).catch(() => null);
      if (!m || slot !== s) return;
      open.forEach((f) => f(m));   // was dieser Tab gerade erst schreibt, gilt schon
      map = m;
      changed?.();
    });
    return work;
  };
  window.addEventListener('storage', (ev) => { if (key && ev.key === slot) again(); });
  return {
    /** Was dieser Tab schrieb, ist gespeichert, und was ein anderer schrieb, ist gelesen */
    fresh: () => (key ? again() : Promise.resolve()),
    async open(words, id) {
      const raw = await crypto.subtle.digest('SHA-256', te.encode(`${label}\u0000${words}`));
      await work;   // was noch auf dem Weg ist (kurz vor dem Sperren), zuerst
      const k = await crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt', 'decrypt']), s = prefix + id;
      const m = await load(k, s).catch(() => new Map());
      key = k; slot = s; map = m; open = [];
    },
    close() { key = null; slot = ''; map = new Map(); open = []; },
    ready: () => !!key,
    map: () => map,
    /** `f` aendert die Karte; gilt hier sofort und danach im gespeicherten Stand */
    change(f) {
      if (!key) return Promise.resolve();
      const k = key, s = slot;
      f(map);
      open.push(f);
      work = work.then(() => alone(s, async () => {
        const m = await load(k, s).catch(() => new Map());
        f(m);
        await store(k, s, m);
      })).catch((err) => failed?.(err)).then(() => { open = open.filter((x) => x !== f); });
      return work;
    },
  };
}

// Merker, die nur dieser Browser hat: bezahlte Reservierungen, angefangene Dateien, Rueckhol-Notizen. Schluessel = "bereich:name"
const kept = safe({ prefix: 'arcade-marks:', label: 'arcade-marks-v1', changed: () => X.marked?.(), failed: () => X.full?.() });
const told = [];   // wer beim Entsperren etwas aus der alten, offenen Ablage holt
export const marks = {
  open: async (words, id) => { await kept.open(words, id); for (const f of told) { try { f(id); } catch { /* egal */ } } },
  close: () => kept.close(),
  ready: () => kept.ready(),
  get: (area, name) => kept.map().get(`${area}:${name}`) ?? null,
  /** alle Eintraege eines Bereichs: [[name, wert], …] */
  all: (area) => [...kept.map()].filter(([k]) => k.startsWith(`${area}:`)).map(([k, v]) => [k.slice(area.length + 1), v]),
  set: (area, name, v) => kept.change((m) => { if (v == null) m.delete(`${area}:${name}`); else m.set(`${area}:${name}`, v); }),
  /** Vor Paket 2 lagen manche Merker offen im Browser: `f(localId)` holt sie einmal herein und loescht sie dort */
  adopt: (f) => { told.push(f); },
};

// ------------------------------------------------------------------ Bilder (Paket 7: aus arc.js hierher, auch die Anhaenge brauchen sie)
/** Was fuer ein Bild das ist, nach seinen ersten Bytes; '' = keines, das die Seite zeigt */
export const picType = (b) => (b[0] === 0x89 && b[1] === 0x50 ? 'image/png' : b[0] === 0xff && b[1] === 0xd8 ? 'image/jpeg'
  : b[0] === 0x52 && b[1] === 0x49 && b[8] === 0x57 && b[9] === 0x45 ? 'image/webp' : b[0] === 0x47 && b[1] === 0x49 ? 'image/gif' : '');
/** Die Seite erlaubt Bilder nur von sich selbst und als data: (CSP), nicht als blob: */
export const dataUrl = (b, type) => new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result); r.onerror = no; r.readAsDataURL(new Blob([b], { type })); });
export const bytes = (n) => (n < 1000 ? `${n} bytes` : `${(n / 1000).toFixed(n < 10000 ? 1 : 0)} KB`);

// ------------------------------------------------------------------ Ansichten still auffrischen (D1, LW3)
const FIELDS = 'input[id], select[id], textarea[id]';
const first = new WeakMap();   // Feld -> was die Seite selbst hineingeschrieben hat
const valueOf = (f) => (f.type === 'file' ? f.files.length : f.type === 'checkbox' ? f.checked : f.value);
const touched = (f) => !first.has(f) || first.get(f) !== valueOf(f);
const tellField = (f, name) => f.dispatchEvent(new Event(name, { bubbles: true }));
/** Nach dem Zeichnen: so sehen die Felder unberuehrt aus */
export const remember = (el) => el.querySelectorAll(FIELDS).forEach((f) => first.set(f, valueOf(f)));
/** Hat hier jemand etwas eingetragen oder ausgewaehlt? */
export const typedIn = (el) => [...el.querySelectorAll(FIELDS)].some(touched);
/** Nach dem Senden: die Felder dieses Kastens fangen wieder von vorn an (eine Auswahl bleibt) */
export function clear(box) {
  box.querySelectorAll(FIELDS).forEach((f) => {
    if (f.tagName === 'SELECT' || !touched(f)) return;
    if (f.type === 'checkbox') { f.checked = !!first.get(f); return tellField(f, 'change'); }
    f.value = f.type === 'file' ? '' : first.get(f) ?? '';
    tellField(f, f.type === 'file' ? 'change' : 'input');
  });
}
/** Was jemand in `from` eingetragen hat, ins frisch gezeichnete `to` uebernehmen; zurueck kommt eine Funktion, die Fokus und
 *  Schreibmarke setzt. Je Kasten (.box): gibt es dort eine Auswahl nicht mehr, faengt der Kasten neu an, damit nie etwas
 *  anderes gemeint ist als gewaehlt wurde */
function carry(from, to) {
  const on = document.activeElement, groups = new Map();
  let focus = () => {};
  from.querySelectorAll(FIELDS).forEach((f) => { const b = f.closest('.box'), g = b && from.contains(b) ? b : from; groups.set(g, [...(groups.get(g) || []), f]); });
  const twin = (f) => { const n = to.querySelector(`#${CSS.escape(f.id)}`); return n && n.type === f.type ? n : null; };
  for (const fs of groups.values()) {
    if (!fs.some(touched) && !fs.includes(on)) continue;
    // ein Kasten gehoert zu einem Ding (data-for): was fuer das eine getippt ist, gilt nicht fuer das andere
    if ((fs[0].closest('.box')?.dataset.for || '') !== (twin(fs[0])?.closest('.box')?.dataset.for || '')) continue;
    if (fs.some((f) => f.tagName === 'SELECT' && ![...(twin(f)?.options || [])].some((o) => o.value === f.value))) continue;
    for (const f of fs) {
      const n = twin(f);   // jedes Mal frisch: eine Auswahl kann Felder zeigen
      if (!n) continue;
      if (f.tagName === 'SELECT') { if (n.value !== f.value) { n.value = f.value; tellField(n, 'change'); } continue; }
      if (!touched(f)) continue;
      if (f.type === 'file') { n.files = f.files; tellField(n, 'change'); continue; }
      if (f.type === 'checkbox') { if (n.checked !== f.checked) { n.checked = f.checked; tellField(n, 'change'); } continue; }
      if (n.value !== f.value) { n.value = f.value; tellField(n, 'input'); }   // aus dem Entwurf steht es oft schon da: dann nicht noch einmal pruefen
    }
    if (fs.includes(on)) focus = () => { const n = twin(on); n?.focus({ preventScroll: true }); try { n?.setSelectionRange(on.selectionStart, on.selectionEnd); } catch { /* nicht jedes Feld hat eine Schreibmarke */ } };
  }
  return focus;
}
/** Zum Vergleichen: ohne Meldungen (ausser data-fact: das ist Inhalt), ohne die Zeilen unter Zahlenfeldern und ohne, was stehen bleibt (data-keep) oder sich von selbst aendert
 *  (data-still: Gebuehrenzeile, Pruefung beim Tippen, kleine Bilder) */
function looks(el) {
  const c = el.cloneNode(true);
  c.querySelectorAll('.numline, .msg:not([data-fact])').forEach((x) => x.remove());
  c.querySelectorAll('[data-keep], [data-still]').forEach((x) => { x.innerHTML = ''; });
  return c.innerHTML;
}
/** Gleich noch einmal fragen? Die Box ist gerade weg oder liest noch einen neuen Block; ein echtes Nein bleibt eins */
export const later = (err) => !!err.lost || err.status >= 500 || /catching up/.test(err.raw || '');
/** Die Kaesten `olds` neu zeichnen, ohne dass etwas springt: `fill(...neue)` zeichnet unsichtbar daneben. Erst wenn alles da ist
 *  und `may()` es erlaubt, tauschen sie den Platz, und nur, wenn etwas anders aussieht. Gleiche `data-keep`-Teile (ein Bild, ein
 *  Film) ziehen um statt neu zu laden. -> die Kaesten, die jetzt gelten, oder null, wenn es gerade nicht ging */
export async function renew(olds, fill, may = () => true) {
  const news = olds.map((o) => { const n = o.cloneNode(false); n.classList.add('hidden'); o.after(n); return n; });
  const drop = (r) => { news.forEach((n) => n.remove()); return r; };
  try { await fill(...news); } catch (err) { drop(); throw err; }
  if (olds.some((o) => !o.isConnected) || !may()) return drop(null);
  if (olds.every((o, i) => looks(o) === looks(news[i]))) return drop(olds);
  news.forEach(remember);
  const on = document.activeElement;
  const focus = olds.map((o, i) => carry(o, news[i]));
  olds.forEach((o, i) => {
    o.querySelectorAll('[data-keep]').forEach((k) => news[i].querySelector(`[data-keep="${CSS.escape(k.dataset.keep)}"]`)?.replaceWith(k));
    if (!o.classList.contains('hidden')) news[i].classList.remove('hidden');
    o.remove();
  });
  focus.forEach((f) => f());
  if (on?.isConnected && on !== document.activeElement) on.focus({ preventScroll: true });   // es zog mit einem data-keep-Teil um
  return news;
}

// ------------------------------------------------------------------ Eine neue Version der Seite (LW7)
let newest = 0, askedAt = 0;
/** Nachsehen, ob es eine neuere Seite gibt als die in diesem Tab; sie sagt es im Kopf, neu geladen wird nur auf Knopfdruck */
export async function watchVersion(mine, now = false) {
  if (!mine || document.hidden || newest > mine || (!now && Date.now() - askedAt < 120e3)) return;
  askedAt = Date.now();
  try {
    const r = await fetch('/', { cache: 'no-store', credentials: 'same-origin' });
    const n = r.ok ? Number(/app\.js\?v=(\d+)/.exec(await r.text())?.[1] || 0) : 0;
    if (n > mine) { newest = n; X.live('version', { kind: 'ok', text: 'A new version is ready', foot: 'Reload when it suits you. After that you need your password again.', button: 'Reload', act: () => location.reload() }); }
  } catch { /* beim naechsten Mal */ }
}
