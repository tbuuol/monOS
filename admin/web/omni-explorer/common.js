// Was die drei Explorer (Omni, Ordinals, MoonBrix) gemeinsam haben (Website-Plan 2026-12-26, Paket 8: F11, F12, F13, LW6): eine Suche verstehen,
// eine Adresse ihrer Kette zuordnen, die Wege in die anderen Explorer, auf die eigene Transaktions-Seite und zurueck ins offene Wallet.
// Von hier geht nie etwas los: auch "Open in my wallet" waehlt im Wallet nur aus, gesendet wird dort erst mit der gewohnten Bestaetigung.
const esc = (v) => String(v ?? '').replace(/[&<>"'`]/g, (c) => `&#${c.charCodeAt(0)};`), e1 = encodeURIComponent;

/** Die Ketten, wie die Explorer sie nennen. `arc`: ihr Name in der Arcade. Dahinter das erste Byte ihrer Adressen (Legacy, Nested, dessen alte Form; pq: Kotias Quantum Q) und der Anfang von SegWit, aus arcade-chain/src/params.rs */
const CHAIN = {
  kot: { arc: 'kot', name: 'Kotia', unit: 'KOT', legacy: 46, nested: 45, pq: 58 },
  ltc: { arc: 'ltc', name: 'Litecoin', unit: 'LTC', legacy: 48, nested: 50, old: 5, hrp: 'ltc' },
  btc: { arc: 'btc', name: 'Bitcoin', unit: 'BTC', legacy: 0, nested: 5, hrp: 'bc' },
  tltc: { arc: 'ltctest', name: 'Litecoin testnet', unit: 'tLTC', legacy: 111, nested: 58, old: 196, hrp: 'tltc' },
  tbtc: { arc: 'btctest', name: 'Bitcoin testnet4', unit: 'tBTC', legacy: 111, nested: 196, hrp: 'tb' },
};
/** Die Explorer und auf welchen Ketten es sie gibt */
const EX = {
  omni: { base: '/omni-explorer', name: 'Omni', at: { ltc: '', tltc: '/tltc', tbtc: '/tbtc' } },
  ord: { base: '/ord-explorer', name: 'Ordinals', at: { ltc: '', tltc: '/tltc', tbtc: '/tbtc' } },
  mb: { base: '/moonbrix-explorer', name: 'MoonBrix', at: { kot: '', ltc: '/ltc', btc: '/btc', tltc: '/tltc', tbtc: '/tbtc' } },
};
const TXID = /^[0-9a-f]{64}$/i;
/** Omni steht nur auf den Adressarten, die Omni Core kennt */
export const OMNI_ONLY = 'Omni tokens can only be on Legacy and Nested SegWit addresses.';
const canBe = (ex, kind) => ex !== 'omni' || kind === 'legacy' || kind === 'nested';

// ------------------------------------------------------------------ Adressen
const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz', B32 = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l';
function base58(s) {
  let n = 0n;
  for (const c of s) { const i = B58.indexOf(c); if (i < 0) return null; n = n * 58n + BigInt(i); }
  const b = [];
  for (; n > 0n; n >>= 8n) b.unshift(Number(n & 255n));
  for (const c of s) { if (c !== '1') break; b.unshift(0); }
  return Uint8Array.from(b);
}
/** SegWit: bech32 fuer Fassung 0, bech32m ab 1 (BIP 173, 350) */
function bech32(s) {
  const at = s.lastIndexOf('1'), hrp = [...s.slice(0, at)].map((c) => c.charCodeAt(0)), data = [...s.slice(at + 1)].map((c) => B32.indexOf(c));
  if (at < 1 || data.length < 8 || data.includes(-1)) return null;
  let c = 1;
  for (const v of [...hrp.map((x) => x >> 5), 0, ...hrp.map((x) => x & 31), ...data]) {
    const top = c >>> 25;
    c = ((c & 0x1ffffff) << 5) ^ v;
    [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3].forEach((g, i) => { if ((top >> i) & 1) c ^= g; });
  }
  return { hrp: s.slice(0, at), kind: data[0] === 0 ? 'segwit' : 'taproot', whole: c === (data[0] === 0 ? 1 : 0x2bc830a3) };
}
const sha = async (b) => new Uint8Array(await crypto.subtle.digest('SHA-256', b));
/** Ist das eine Adresse, und von welcher Kette? -> null oder {kind, nets: die Ketten, die uebliche zuerst, first: ihr erstes Byte, whole(): stimmt ihre Pruefsumme} */
export function addressOf(text) {
  const t = String(text ?? '').trim(), low = t.toLowerCase(), all = Object.keys(CHAIN);
  if (t === low || t === t.toUpperCase()) {
    const b = bech32(low), net = b && all.find((k) => CHAIN[k].hrp === b.hrp);
    if (net) return { kind: b.kind, nets: [net], whole: async () => b.whole };
  }
  const b = /^[1-9A-HJ-NP-Za-km-z]{25,36}$/.test(t) ? base58(t) : null;
  if (b?.length !== 25) return null;
  const is = (k) => all.filter((n) => CHAIN[n][k] === b[0]), legacy = is('legacy'), nets = legacy.length ? legacy : [...is('nested'), ...is('old')];
  if (!nets.length) return null;
  return { kind: legacy.length ? 'legacy' : 'nested', nets, first: b[0], whole: async () => {
    if (!globalThis.crypto?.subtle) return true;   // ohne https rechnet der Browser hier nicht: dann gilt die Form
    const h = await sha(await sha(b.subarray(0, 21)));
    return b.subarray(21).every((x, i) => x === h[i]);
  } };
}

// ------------------------------------------------------------------ Suchen
/** Zahlen so, wie die Seiten sie schreiben: "1,236,675", "#1000", "840,000.litemap". `hash`: der Dienst kennt "#" selbst (Omni: Token, Ordinals: Inschrift) */
export function clean(text, hash) {
  const t = text.trim(), m = /^(#?)\s*(-?(?:\d{1,3}(?:,\d{3})+|\d+))(\.(?:lite|bit)map)?$/i.exec(t);
  return m ? `${hash ? m[1] : ''}${m[2].replaceAll(',', '')}${m[3] || ''}` : t;
}
const link = (href, text, on, tab) => `<a class="pg${on ? ' on' : ''}" href="${esc(href)}"${tab ? ' target="_blank" rel="noopener"' : ''}>${esc(text)}</a>`;
const says = (text, links = []) => `<p>${esc(text)}</p>${links.length ? `<p class="hint">${links.join('')}</p>` : ''}`;
const or = (l) => (l.length < 2 ? l.join('') : `${l.slice(0, -1).join(', ')} or ${l.at(-1)}`);
/** Nichts gefunden (F12): oft sagt schon das Getippte, wo es hingehoert. `me`: dieser Explorer, `usual`: der uebliche Satz -> HTML */
export async function nothing(me, net, text, usual) {
  const a = addressOf(text), here = CHAIN[net].name;
  if (a && !await a.whole()) return says('This looks like an address, but something in it is not right: a typo, or a piece is missing.');
  if (a) {
    // im selben Explorer auf der richtigen Kette, sonst in den anderen. Eine Adresse dieser Kette kommt nur bei Omni hierher: dort hat nur eine Seite, was je Token hatte
    const mine = a.nets.includes(net), nets = mine ? [net] : a.nets;
    const own = !mine && canBe(me, a.kind) ? nets.filter((n) => EX[me].at[n] !== undefined) : [], to = (ex, n) => `${EX[ex].base}${EX[ex].at[n]}/address/${e1(text)}`;
    const l = own.map((n, i) => link(to(me, n), `Show it on ${CHAIN[n].unit}`, !i));
    for (const ex of Object.keys(EX)) {
      const n = ex !== me && canBe(ex, a.kind) && nets.find((x) => EX[ex].at[x] !== undefined);
      if (n) l.push(link(to(ex, n), `In the ${EX[ex].name} Explorer`, !l.length));
    }
    // Kotias Q-Adressen und Nested auf Litecoin testnet haben dasselbe erste Byte
    const what = net === 'kot' && a.first === CHAIN.kot.pq ? 'On Kotia this is a Quantum Q address. Names, tokens and NFTs are only on Classic addresses there (they begin with K), so there is nothing to show. Some addresses of Litecoin testnet look the same.'
      : mine ? `Nothing found on ${here} for this address.` : `This is a ${or([...(a.first === CHAIN.kot.pq ? ['Kotia (Quantum Q)'] : []), ...a.nets.map((n) => CHAIN[n].name)])} address, and you are looking at ${here}.`;
    return says(`${what}${canBe(me, a.kind) ? '' : ` ${OMNI_ONLY}`}`, l);
  }
  if (TXID.test(text)) return says(`This explorer knows nothing about such a transaction on ${here}: it may be an ordinary one.`, [link(txPage(net, text), `Look it up on ${CHAIN[net].unit} ↗`, true, true)]);
  return says(usual);
}

// ------------------------------------------------------------------ Wege
/** Die eigene Seite fuer jede Transaktion (/tx/), statt fremder Explorer (F11) */
export const txPage = (net, txid) => `/tx/#${CHAIN[net].arc}/${txid}`;
/** Dieselbe Art Seite auf einer anderen Kette (F13). `at`: {page, arg, q}, `lists`: Einzelseite -> ihre Liste, `seek`: was zu dieser Seite gefuehrt hat. Gesuchtes kommt mit, wenn es das dort geben kann */
export function sameOn(net, at, lists, seek) {
  const text = at.page === 'search' ? at.q.q : at.page === 'address' ? at.arg : seek, a = addressOf(text);
  if (a) return a.nets.includes(net) ? `address/${e1(text)}` : '';
  if (text && !/^[0-9a-f]{64}/i.test(text)) return `search?${new URLSearchParams({ q: text })}`;   // Transaktionen und Inschriften gibt es nur auf ihrer Kette
  const page = lists[at.page] ?? at.page, { kind, sort, q } = at.q, keep = new URLSearchParams(Object.entries({ kind, sort, q }).filter(([, v]) => v)).toString();
  return page === 'home' || page === 'search' ? '' : `${page}${page === at.page && keep ? `?${keep}` : ''}`;
}
/** Auf Adress-Seiten: dieselbe Adresse in den anderen Explorern, nur wo ihre Art dort vorkommen kann */
export function sameAddress(me, net, address) {
  const kind = addressOf(address)?.kind, l = Object.keys(EX).filter((k) => k !== me && EX[k].at[net] !== undefined && canBe(k, kind));
  return l.length ? `<p class="same">Same address in: ${l.map((k) => `<a href="${EX[k].base}${EX[k].at[net]}/address/${esc(e1(address))}">${EX[k].name}</a>`).join(' · ')}</p>` : '';
}
/** Der Fuss ist in allen dreien derselbe. Die anderen Explorer oeffnen auf derselben Kette, wo es sie dort gibt */
export function foot(me, net) {
  document.querySelectorAll('.foot [data-ex]').forEach((l) => { const k = l.dataset.ex; l.href = `${EX[k].base}${EX[k].at[net] ?? ''}/`; if (k === me) l.setAttribute('aria-current', 'true'); });
}

// ------------------------------------------------------------------ "Open in my wallet" (LW6)
/** `area` und `key`: welches Ding, siehe SEES in app.js. Ein kurzer Knopf in einer Zeile bekommt sein eigenes Wort */
export const wallet = (net, area, key, word = '') => `<a class="pg wal${word ? ' sm' : ''}" data-wal href="/#see/${CHAIN[net].arc}/${area}/${esc([].concat(key).map(e1).join('/'))}"${word ? ' title="Open in my wallet"' : ''}>${word || 'Open in my wallet'}</a>`;
/** Ein Name auf Kotia fuehrt zur Karte der Person */
export const person = (name) => `<a class="pg wal" data-wal href="/#who/${esc(e1(name))}">Open in my wallet</a>`;

/** Die Arcade-Tabs dieses Browsers fragen (ein gesperrter antwortet nach den offenen); die erste Antwort zaehlt. Keine -> null */
const ask = (q, ms) => new Promise((done) => {
  let bc;
  try { bc = new BroadcastChannel('arcade-seal'); } catch { done(null); return; }
  const id = Math.random().toString(36).slice(2), end = (v) => { clearTimeout(t); bc.close(); done(v); }, t = setTimeout(() => end(null), ms);
  bc.onmessage = (e) => { if (e.data?.a === q.q && e.data.id === id) end(e.data); };   // antwortet app.js others
  bc.postMessage({ ...q, id });
});
let told = null;
function tell(text) {
  told?.remove();
  told = document.createElement('p');
  told.className = 'told'; told.setAttribute('role', 'status'); told.textContent = text;
  document.body.append(told);
  const mine = told;
  setTimeout(() => mine.remove(), 9000);
}
document.addEventListener('click', async (e) => {
  const l = e.target.closest?.('a[data-wal]');
  if (!l || e.defaultPrevented || e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
  e.preventDefault();
  // erst fragen, wer da ist, dann genau EINEN Tab springen lassen
  const one = await ask({ q: 'here' }, 400), r = one?.tab ? await ask({ q: 'see', tab: one.tab, to: new URL(l.href).hash }, 1200) : null;
  if (r?.busy) { tell('Your wallet waits for your answer to a confirmation. Please answer it there first.'); return; }
  if (!r) { location.href = l.href; return; }   // kein Arcade-Tab mit den Woertern: die Arcade oeffnet sich hier und fuehrt nach dem Anmelden dorthin
  window.close();
  setTimeout(() => tell(one.locked ? 'Your wallet is locked. Unlock it in your other tab, and it is there.' : 'It is open in your other tab.'), 300);   // sich selbst schliessen darf ein Tab nur ohne eigenen Verlauf
});
