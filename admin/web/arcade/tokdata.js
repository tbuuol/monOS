// Datenfeld der Omni-Token und die grantdata der NFTs: Bild, Name, Beschreibung, Ersteller statt rohem Text
// (Plan /state/log/token-datenfeld-plan-2026-12-24.md, Nutzer 2026-12-24 "Ja, so bauen").
//   Gelesen werden alle Formen, die es gibt: nur die Inschrift-ID, epic, artifactual/artefactual, {"ipfs"} und das
//   Liteverse-Format {'image':'ipfs://…'} mit ' oder ". Geschrieben wird nur noch die Inschrift-ID (<txid>i0).
//   Inschriften kommen aus dem Index der eigenen Box (/api/ord/content), Bilder nur als <img> aus einer data:-URL.
//   Fremde Bilder (IPFS, Weblinks) erst nach einem Klick, in einem abgeschotteten Rahmen (extern.html): die strenge Regel
//   dieser Seite (hier liegen die Schluessel) bleibt, wie sie ist. Die Box holt keine fremden Bilder.

// ipfs.io, dweb.link und w3s.link liefern seit 2026 keine Bilder mehr direkt aus
export const GATEWAYS = ['gateway.pinata.cloud', 'ipfs.filebase.io'];
const MAX_PICS = 4;
const ID = /^[0-9a-f]{64}(i\d{1,6})?$/i;
const CID = '(?:Qm[1-9A-HJ-NP-Za-km-z]{44}|ba[a-z2-7]{50,100})';

/** <txid>i<n> in Kleinbuchstaben; eine reine txid heisst i0; sonst null */
export function inscId(s) {
  const t = String(s ?? '').trim();
  if (!ID.test(t)) return null;
  return t.length === 64 ? `${t.toLowerCase()}i0` : t.toLowerCase();
}

/** Ein Bildverweis: Inschrift, IPFS oder https-Link; sonst null */
export function source(s, video = false) {
  const t = String(s ?? '').trim().replace(/\\\//g, '/');
  const insc = inscId(t);
  if (insc) return { insc };
  let m = new RegExp(`^(?:ipfs://)?(?:ipfs/)?(${CID})(/[^?#\\s]*)?$`).exec(t);
  if (!m && /^https?:\/\//i.test(t)) m = new RegExp(`/ipfs/(${CID})(/[^?#\\s]*)?`).exec(t) || new RegExp(`^https?://(${CID})\\.ipfs\\.[^/]+(/[^?#\\s]*)?`, 'i').exec(t);
  if (m) {
    const path = (m[2] || '').split('/').map((x) => { try { return encodeURIComponent(decodeURIComponent(x)); } catch { return encodeURIComponent(x); } }).join('/');
    return { urls: GATEWAYS.map((g) => `https://${g}/ipfs/${m[1]}${path}`), ipfs: true, video };
  }
  try { const u = new URL(t); if (u.protocol === 'https:' && !u.username && !u.password) return { urls: [u.href], video }; } catch { /* kein Link */ }
  return null;
}

/** JSON lesen, auch mit ' statt " und in ueberzaehligen Anfuehrungszeichen; kaputtes: die Felder einzeln heraus */
function fields(text) {
  let t = text.trim();
  if (/^"\s*\{.*\}\s*"$/s.test(t)) t = t.slice(1, -1).trim();
  if (!t.startsWith('{')) return null;
  for (const v of [t, t.replace(/([{,:]\s*)'|'(\s*[,:}])/g, '$1"$2')]) {
    try { const j = JSON.parse(v); if (j && typeof j === 'object' && !Array.isArray(j)) return j; } catch { /* naechste Form */ }
  }
  const out = {};
  for (const k of ['image', 'ipfs', 'content', 'json', 'type', 'name', 'description', 'attributes']) {
    const m = new RegExp(`["']${k}["']\\s*:\\s*["'](.*?)["']?\\s*(?:,\\s*["']\\w+["']\\s*:|\\}\\s*$|$)`, 's').exec(t);
    if (m) out[k] = m[1];
  }
  return Object.keys(out).length ? out : null;
}

const str = (v) => (v == null ? '' : typeof v === 'object' ? (Object.keys(v).length ? JSON.stringify(v) : '') : String(v)).trim();
const isVideo = (t) => /^video/i.test(str(t));

/** Das Feld eines Tokens oder NFTs. form: empty | text | insc (die Inschrift selbst sagt, was sie ist) | fields */
export function parse(raw) {
  const text = String(raw ?? '');
  const none = { form: 'text', insc: null, pics: [], name: '', description: '', attributes: '', text };
  if (!text.trim()) return { ...none, form: 'empty' };
  const id = inscId(text);
  if (id) return { ...none, form: 'insc', insc: id };
  const j = fields(text);
  if (!j) return none;
  const known = { name: str(j.name), description: str(j.description), attributes: str(j.attributes) };
  const ref = inscId(j.json);
  if (ref) return { ...none, ...known, form: 'insc', insc: ref };
  const list = [j.image, j.content, j.ipfs].find((v) => v != null && v !== '');
  const kinds = [].concat(j.type ?? '');
  const pics = [].concat(list ?? []).slice(0, MAX_PICS).map((x, i) => source(x, isVideo(kinds[i] ?? kinds[0]))).filter(Boolean);
  // epic mit einer Inschrift: auch hier sagt die Inschrift selbst, was sie ist
  if (pics.length === 1 && pics[0].insc) return { ...none, ...known, form: 'insc', insc: pics[0].insc };
  if (!pics.length && !(known.name && known.description)) return none;
  return { ...none, ...known, form: 'fields', pics };
}

/** Der Inhalt einer JSON-Inschrift: Ersteller, Bilder, Beschreibung (genau eine Stufe tief); null = kein solches JSON */
export function parseJson(text) {
  let j;
  try { j = JSON.parse(text); } catch { return null; }
  if (!j || typeof j !== 'object' || Array.isArray(j)) return null;
  const kinds = [].concat(j.type ?? '');
  const pics = [].concat(j.content ?? j.image ?? []).slice(0, MAX_PICS).map((x, i) => source(x, isVideo(kinds[i] ?? kinds[0]))).filter(Boolean);
  const description = str(j.data?.description ?? j.description);
  if (!pics.length && !description) return null;
  return { creator: str(j.creator), name: str(j.name), description, pics };
}

// ------------------------------------------------------------------ Zeichnen
let X = null, chain = () => '', ask = false;
/** `onclick`: auch Bilder aus Inschriften erst nach einem Klick (der oeffentliche Omni-Explorer, Nutzer 2026-12-24) */
export function setup(helpers, net, onclick = false) { X = helpers; chain = net; ask = onclick; }
const e = (v) => X.esc(v);

const contents = new Map();   // Kette:id -> Promise des Inhalts; Fehler werden nicht gemerkt
export function content(id) {
  const k = `${chain()}:${id}`;
  if (!contents.has(k)) contents.set(k, X.api('/api/ord/content', { chain: chain(), id }).catch((err) => { contents.delete(k); throw err; }));
  return contents.get(k);
}
const isImage = (c) => /^image\/(png|jpeg|gif|webp|avif|svg\+xml)$/.test(String(c.content_type || '')) && !c.content_encoding && c.base64 != null;

/** Alles, was zu einem Feld gehoert, Inschrift aufgeloest: {…parse, creator, shown: Inhalt der Inschrift, problem} */
export async function resolve(raw) {
  const p = parse(raw);
  if (!p.insc) return p;
  let c;
  try { c = await content(p.insc); } catch (err) { return { ...p, problem: /no such inscription|not found/.test(err.message) ? 'This inscription is not in our index.' : err.message }; }
  const j = c.text != null ? parseJson(c.text) : null;
  if (!j) return { ...p, shown: c };
  return { ...p, creator: j.creator, name: p.name || j.name, description: j.description || p.description, pics: j.pics };
}

const loaded = new Set();   // Bilder, die der Nutzer auf dieser Seite schon geladen hat (bis zum Neuladen)

function external(el, s) {
  const key = s.urls[0], hosts = s.urls.map((u) => new URL(u).host);
  const own = `<a class="small" href="${e(key)}" target="_blank" rel="noopener noreferrer">Open the source yourself</a>`;
  const show = () => {
    loaded.add(key);
    const f = document.createElement('iframe');
    f.className = 'tdframe'; f.title = 'External picture'; f.referrerPolicy = 'no-referrer';
    f.setAttribute('sandbox', 'allow-scripts');
    f.src = `/extern.html#${encodeURIComponent(JSON.stringify({ urls: s.urls, video: !!s.video }))}`;
    el.replaceChildren(f);
    el.insertAdjacentHTML('beforeend', `<p class="muted small">From ${e(hosts[0])}, not from this Arcade. ${own}</p>`);
  };
  if (loaded.has(key)) return show();
  el.innerHTML = `<div class="tdext"><button type="button" class="alt">Load ${s.video ? 'video' : 'picture'}</button>
    <p class="muted small">It lies on an external server: <b>${e(hosts[0])}</b>${hosts[1] ? ` (or ${e(hosts[1])})` : ''}. When you load it, that server sees your IP address.</p></div>`;
  el.querySelector('button').onclick = show;
}

function picture(el, c, big) {
  if (c.too_large) { el.innerHTML = `<span class="muted small">${e(c.content_type)} · ${e(c.size)} bytes (too large for a preview)</span>`; return; }
  if (isImage(c) && ask && !loaded.has(c)) {
    el.innerHTML = `<div class="tdext"><button type="button" class="alt">Load picture</button>
      <p class="muted small">From an inscription · ${e(c.content_type)} · ${e(c.size)} bytes</p></div>`;
    el.querySelector('button').onclick = () => { loaded.add(c); picture(el, c, big); };
    return;
  }
  if (isImage(c)) {
    const img = document.createElement('img');
    img.alt = ''; img.className = 'dimg'; img.src = `data:${c.content_type};base64,${c.base64}`;
    el.replaceChildren(img);
    return;
  }
  if (c.text != null) { el.innerHTML = `<pre class="dtext">${e(big ? c.text : c.text.slice(0, 160))}</pre>`; return; }
  el.innerHTML = `<span class="muted small">${e(c.content_type || '?')} · ${e(c.size)} bytes</span>`;
}

/** Bild(er), Name, Ersteller, Beschreibung in `el`. false = nichts Lesbares, der Aufrufer zeigt den Text */
export async function view(el, raw, still = () => true) {
  const r = await resolve(raw);
  if (!el.isConnected || !still()) return true;
  if (r.form === 'empty' || r.form === 'text') { el.innerHTML = ''; return false; }
  const boxes = r.shown ? 1 : r.pics.length;
  const row = (k, v) => (v ? `<b>${k}</b><span class="brk">${e(v)}</span>` : '');
  const rows = row('Name', r.name) + row('Creator', r.creator) + row('Description', r.description) + row('Attributes', r.attributes)
    + (r.insc ? `<b>Inscription</b><span class="mono brk small">${e(r.insc)}</span>` : '');
  el.innerHTML = `${boxes ? `<div class="tdpics${boxes > 1 ? ' many' : ''}">${'<div class="dbig"><p class="muted">Loading …</p></div>'.repeat(boxes)}</div>` : ''}
    ${r.problem ? `<p class="msg wait">${e(r.problem)}</p>` : ''}${rows ? `<div class="kv">${rows}</div>` : ''}`;
  const at = el.querySelectorAll('.dbig');
  if (r.shown) picture(at[0], r.shown, true);
  else r.pics.forEach((s, i) => {
    if (s.urls) return external(at[i], s);
    return content(s.insc).then((c) => picture(at[i], c, true)).catch((err) => { at[i].innerHTML = `<span class="muted small">${e(err.message)}</span>`; });
  });
  return true;
}

/** Kleines Bild fuer die Kachel: nur aus einer Inschrift, sonst null */
export async function thumb(raw) {
  const r = await resolve(raw).catch(() => null);
  const c = r?.shown || (r?.pics?.[0]?.insc ? await content(r.pics[0].insc).catch(() => null) : null);
  return c && isImage(c) ? `data:${c.content_type};base64,${c.base64}` : null;
}
