// Der Tresor dieses Browsers (Paket 4, Nutzer 2026-12-27): alle Wallets, die jemand hier benutzt, zusammen in einem versiegelten
// Block mit einem Passwort. 12 Woerter = ein Wallet; mehrere stehen mit " | " dazwischen im selben Text. Ein Block mit nur einem
// Wallet sieht darum genauso aus wie vorher (crypto.js arcadeSeal: PBKDF2-SHA512 600 000, AES-256-GCM).
//
// Das Passwort selbst bleibt nirgends. Behalten wird nur der daraus gerechnete Schluessel, im Speicher dieses Tabs und so, dass
// ihn auch diese Seite nicht mehr auslesen kann: damit kommt ein Wallet dazu oder geht weg, ohne noch einmal zu fragen.
//
//   Tab       sessionStorage: Neuladen = gesperrt, das Passwort oeffnet; Tab zu = weg
//   gemerkt   IndexedDB, nur nach "Remember on this device"
// Nie im Browser-Speicher: die Woerter offen, Schluessel, Adressen. Zu welchen Wallets ein Block gehoert, steht als Hash dabei
// (`id`, bei mehreren `ids`): so gilt "Sign out" in allen Tabs genau fuer diese, und eine Anmeldung ersetzt keinen Block ungefragt.
import * as C from './crypto.js?v=18';

const SEAL = 'arcade-sealed', JOIN = ' | ', ROUNDS = 600000, KDF = 'PBKDF2-SHA512';
const enc = new TextEncoder(), dec = new TextDecoder(), hex = C.bytesToHex, bin = C.hexToBytes;
const random = (n) => crypto.getRandomValues(new Uint8Array(n));

/** Ein Wallet in den Merkern dieses Browsers: ein Hash des Anmelde-Schluessels, nie Adresse oder Schluessel */
export const idOf = (pubkey) => hex(C.sha256(enc.encode(`arcade-local:${pubkey}`))).slice(0, 24);
const entry = (words) => ({ words, id: idOf(C.loginKey(words).pubkey) });
/** Zu welchen Wallets ein Block gehoert; Bloecke von vor dem 26.12.2026 sagen es nicht */
export const idsOf = (b) => b?.ids || (b?.id ? [b.id] : []);

// ------------------------------------------------------------------ Wo der Block liegt
const idb = (mode, fn) => new Promise((res) => {
  try {
    const o = indexedDB.open('arcade', 1);
    o.onupgradeneeded = () => o.result.createObjectStore('kv');
    o.onerror = () => res(null);
    o.onsuccess = () => {
      try { const t = o.result.transaction('kv', mode), r = fn(t.objectStore('kv')); t.oncomplete = () => res(r && 'result' in r ? r.result : null); t.onerror = () => res(null); } catch { res(null); }
    };
  } catch { res(null); }
});
export function tab() { try { return JSON.parse(sessionStorage.getItem(SEAL) || 'null'); } catch { return null; } }
export function setTab(b) { try { sessionStorage.setItem(SEAL, JSON.stringify(b)); } catch { /* egal */ } }
export const kept = async () => (await idb('readonly', (st) => st.get(SEAL))) || null;
export const keep = (b = tab()) => (b ? idb('readwrite', (st) => st.put(b, SEAL)) : null);
export const unkeep = () => idb('readwrite', (st) => st.delete(SEAL));
export const any = async () => tab() || await kept();

// ------------------------------------------------------------------ Das Schloss
/** Aus Passwort und Salz: {salt, seal(Text) -> Block, open(Block) -> Text}. Ohne HTTPS gibt es die Rechenfunktion des Browsers
 *  nicht; dann macht es crypto.js mit dem Passwort, das so lange im Speicher des Tabs bleibt */
async function lockOf(password, salt, rounds) {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) {
    const l = { salt, open: (b) => C.arcadeOpen(b, password), async seal(t) { const b = await C.arcadeSeal(t, password); l.salt = b.salt; return b; } };
    return l;
  }
  const base = await subtle.importKey('raw', enc.encode(password), 'PBKDF2', false, ['deriveKey']);
  const key = await subtle.deriveKey({ name: 'PBKDF2', hash: 'SHA-512', salt: bin(salt), iterations: rounds }, base, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
  return {
    salt,
    async seal(t) {
      const nonce = random(12), ct = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: nonce }, key, enc.encode(t)));
      return { kdf: KDF, iterations: rounds, salt, nonce: hex(nonce), sealed: hex(ct) };
    },
    open: async (b) => dec.decode(await subtle.decrypt({ name: 'AES-GCM', iv: bin(b.nonce) }, key, bin(b.sealed))),
    /** Fuer einen anderen Tab mit demselben Schluessel. Ohne das Salz: wer sonst mithoert, kann daran nicht einmal Passwoerter raten */
    async whisper(t) { const { nonce, sealed } = await this.seal(t); return { nonce, sealed }; },
  };
}
async function blockOf(l, list) {
  const b = await l.seal(list.map((w) => w.words).join(JOIN));
  return { ...b, id: list[0].id, ...(list.length > 1 ? { ids: list.map((w) => w.id) } : {}) };
}
const listOf = (text, b) => { const words = text.split(JOIN), ids = idsOf(b); return words.map((w, i) => (ids.length === words.length ? { words: w, id: ids[i] } : entry(w))); };

/** Einen Block mit dem Passwort oeffnen -> Tresor {lock, list, block}; gueltig wird er erst mit take() */
export async function read(block, password) {
  if (block?.kdf !== KDF || !(block.iterations >= 100000)) throw new Error('This page cannot read what is locked in this browser. Please sign in with your 12 words.');
  const lock = await lockOf(password, block.salt, block.iterations);
  let text;
  try { text = await lock.open(block); } catch { throw new Error('The password is wrong.'); }
  const all = listOf(text, block), list = all.filter((w) => !block.gone?.includes(w.id));
  if (!list.length) throw new Error('This wallet was removed from this browser. Please sign in with your 12 words.');
  return { lock, list, block: list.length === all.length && idsOf(block).length === all.length ? block : await blockOf(lock, list) };
}
/** Ein neuer Tresor mit diesen Wallets (12 Woerter je Wallet) und einem neuen Passwort */
export async function create(words, password) {
  const lock = await lockOf(password, hex(random(16)), ROUNDS), list = words.map(entry), block = await blockOf(lock, list);
  if (await lock.open(block) !== words.join(JOIN)) throw new Error('Encryption failed.');
  return { lock, list, block };
}

// ------------------------------------------------------------------ Der offene Tresor dieses Tabs
let lock = null, list = [];   // list: [{words, id}], in der Reihenfolge, in der sie dazukamen
export function take(v) { lock = v.lock; list = v.list; setTab(v.block); }
export function leave() { lock = null; list = []; }
export const wallets = () => list;
export const wordsOf = (id) => list.find((w) => w.id === id)?.words || null;
const mine = (b) => !!b && !!lock && b.salt === lock.salt;
const news = (l, b) => l.whisper?.(JSON.stringify(b)) ?? null;
const OTHER = 'The password was changed in another tab. Reload this page and unlock it with the new password first.';
const alone = (f) => (navigator.locks ? navigator.locks.request('arcade-vault', f) : f());

/** Die Wallets aendern: `f` macht aus der Liste die neue. Was gemerkt ist, wird vorher neu gelesen: ein anderer Tab kann es
 *  inzwischen geaendert haben. Wurde dort das Passwort geaendert, geht es hier erst nach dem Entsperren mit dem neuen.
 *  -> was die anderen Tabs davon erfahren (heard), oder null */
const change = (f) => alone(async () => {
  if (!lock) throw new Error('The page is locked.');
  const k = await kept(), my = mine(k), t = tab();
  if ((t && !mine(t)) || (k && !my && idsOf(k).some((id) => list.some((w) => w.id === id)))) throw new Error(OTHER);
  if (my) try { list = listOf(await lock.open(k), k); } catch { /* dann gilt der Stand dieses Tabs */ }
  const next = f(list);
  if (next === list) return null;
  const b = await blockOf(lock, next);
  list = next; setTab(b);
  if (my) await keep(b);
  return news(lock, b);
});
export const add = (words) => change((l) => (l.some((w) => w.words === words) ? l : [...l, entry(words)]));
export const remove = (ids) => change((l) => { const n = l.filter((w) => !ids.includes(w.id)); return n.length && n.length < l.length ? n : l; });
/** Ein anderer Tab hat den gemerkten Block geaendert: gehoert er zu diesem Passwort, gilt er auch hier */
export async function reread() {
  const k = await kept();
  if (!mine(k)) return;
  try { list = listOf(await lock.open(k), k); setTab(k); } catch { /* egal */ }
}
/** Ein anderer Tab mit demselben Schluessel hat seinen Block geaendert und schickt ihn (news). -> 'list': die Wallets sind jetzt die von
 *  dort · 'password': dort gilt ein neues Passwort, dieser Tab muss neu entsperrt werden · '': nicht fuer diesen Tab */
export async function heard(n) {
  let b;
  try { b = JSON.parse(await lock.open(n)); } catch { return ''; }
  setTab(b);
  if (!mine(b)) return 'password';
  list = listOf(await lock.open(b), b);
  return 'list';
}
/** Nur dieses eine Wallet, mit demselben Passwort versiegelt: das bekommt ein App-Fenster */
export const only = (id) => { const w = list.find((x) => x.id === id); return w && lock ? blockOf(lock, [w]) : null; };

/** Neues Passwort fuer alles, was hier liegt. Der gemerkte Block bekommt es mit, wenn er zum alten gehoert. -> fuer die anderen Tabs */
export async function newPassword(old, fresh) {
  if (!mine(tab())) throw new Error(OTHER);
  try { await read(tab(), old); } catch { throw new Error('The old password is wrong.'); }
  const v = await create(list.map((w) => w.words), fresh);
  return alone(async () => { const my = mine(await kept()), n = await news(lock, v.block); take(v); if (my) await keep(v.block); return n; });
}

/** Nebenan wurden Wallets entfernt, waehrend dieser Tab gesperrt ist: aendern kann er seinen Block nicht, aber beim naechsten
 *  Entsperren faellt es heraus */
export function strike(ids) { const b = tab(); if (b) setTab({ ...b, gone: [...new Set([...(b.gone || []), ...ids])] }); }
/** Diese Wallets sind abgemeldet: der Block des Tabs geht, der gemerkte nur, wenn sonst nichts darin liegt (A1) */
export async function forget(ids, ct = '') {
  try { sessionStorage.removeItem(SEAL); } catch { /* egal */ }
  const k = await kept(), of = idsOf(k);
  if (k && (mine(k) || (of.length ? of.every((id) => ids.includes(id)) : k.sealed === ct))) await unkeep();
  leave();
}
