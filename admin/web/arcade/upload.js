// Eine App veroeffentlichen (Plan MoonBrix S4, Nutzer 2026-12-19 G1/H1/H2; so seit Paket 6: Plan /state/log/website-plan-2026-12-26.md, D7 und D9).
// Die Spielseite, dazu wer will Titelbild und Icon, werden eingeschrieben (Befehl 13), dahinter steht die App selbst (Befehl 27) auf einer eigenen IP
// derselben Kette: eine Karte, meist ein Block (steps.js; grosse Dateien: bigfile.js). Die App gehoert der IP; gleicher Name auf derselben IP =
// neue Version, die alte verschwindet. Name und Beschreibung stehen meist schon in der Datei.
import * as MB from './moonbrix.js?v=10';
import * as K from './kit.js?v=6';
import * as ST from './steps.js?v=4';
import * as BF from './bigfile.js?v=4';
import * as PT from './parts.js?v=4';
import * as MF from './mbfiles.js?v=4';

let X = null;   // Helfer aus app.js: {esc, acct, unlock, loadParams, names(Kette): dort einen Namen holen}
export function setup(ctx) { X = ctx; }
const e = (v) => X.esc(v), at = (el, s) => el.querySelector(s);
const CHAINS = ['kot', 'ltctest', 'btctest', 'ltc', 'btc'];
const full = (x) => `${x.name || x.ip}.${x.tld}`, keyOf = (x) => `${x.tld} ${x.ip}`;

// Was die Regeln erlauben (rules.rs text_ok), in Bytes: Umlaute zaehlen zwei
const LIMITS = { name: ['The name', 60], about: ['The description', 280], version: ['The version', 20], genre: ['The genre', 24], players: ['Players', 20] };
/** Ein Text, wie er auf die Kette kaeme: ohne Umbrueche und Steuerzeichen */
const line = (t) => String(t || '').replace(/[\s\u0000-\u001f\u007f-\u009f]+/g, ' ').trim();
const bytes = (t) => new TextEncoder().encode(t).length;
const tooLong = (f, t) => { const [what, most] = LIMITS[f], over = bytes(line(t)) - most; return over > 0 ? `${what} is too long by ${over} (letters like ä count twice).` : ''; };
const cutTo = (t, most) => { let s = line(t); while (bytes(s) > most) s = s.slice(0, -1); return s.trim(); };
/** Was die Seite selbst ueber sich sagt (gelesen, nicht ausgefuehrt) */
function inside(data) {
  const doc = new DOMParser().parseFromString(new TextDecoder().decode(data.subarray(0, 300000)), 'text/html'), m = doc.querySelector('meta[name="description" i], meta[property="og:description" i]');
  return { name: cutTo(doc.title, LIMITS.name[1]), about: cutTo(m?.content, LIMITS.about[1]) };
}
/** Die letzte Zahl um eins hoeher: 1.0 -> 1.1 */
const nextVersion = (v) => { const m = /^(.*?)(\d+)(\D*)$/.exec(v || ''); return m && bytes(v) < 20 ? `${m[1]}${Number(m[2]) + 1}${m[3]}` : v || ''; };
const onChain = (id, name) => (id ? { id, name, mime: 'image/*', url: `/content/${id}`, pic: `/content/${id}` } : null);

/** Das Formular in `el`. `o`: {net, ips: die eigenen auf dieser Kette, s: die Stelle (parts.js spot), app: die bisherige Version (mb_apps), sent()} */
export function form(el, { net, ips, s, app = null, sent }) {
  const d = PT.draft(s, app ? 'version' : 'app', app?.txid || ''), max = BF.fileMax(net);
  if (app && !d.ready) Object.assign(d, { ready: true, about: app.about || '', version: nextVersion(app.version), genre: app.genre || '', players: app.players || '', rights: app.rights || [], cover: onChain(app.cover, 'the cover so far'), icon: onChain(app.icon, 'the icon so far') });
  el.innerHTML = `<div class="pf"></div><div class="nf"></div><div class="${app ? 'vf' : 'bf'}"></div><div class="asks"></div>
    ${PT.extra(`${app ? '<div class="bf"></div>' : ''}<div class="cf"></div><div class="if"></div>${app ? '' : '<div class="vf"></div>'}<div class="gf"></div><div class="lf"></div>
      ${!app && ips.length > 1 ? `<label for="upip">On your name</label><select id="upip">${ips.map((x) => `<option value="${e(keyOf(x))}"${keyOf(x) === d.ip ? ' selected' : ''}>${e(full(x))}</option>`).join('')}</select>` : ''}`, !!d.open)}
    <div class="ft"></div><p class="muted small">It is yours on the chain at once. On an Arcade its operator switches it on.</p>`;
  let ft = null, old = null;   // `old`: unter diesem Namen gibt es hier schon eine App
  const changed = () => ft?.changed(), more = at(el, '.moreopt'), ip = () => (app ? { tld: app.tld, ip: app.ip, name: ips.find((x) => keyOf(x) === keyOf(app))?.name } : ips.find((x) => keyOf(x) === d.ip) || ips[0]);
  more.ontoggle = () => { d.open = more.open; };
  const rights = () => d.rights || old?.rights || [];
  const asks = () => {
    const box = at(el, '.asks'), on = rights();
    box.innerHTML = d.asks ? `<p class="lbl">The app asks for</p><div class="chips">${MB.APP_RIGHTS.map(([, n]) => `<button type="button" data-chip="${e(n)}" class="${on.includes(n) ? 'on' : ''}" aria-pressed="${on.includes(n)}">${e(n)}</button>`).join('')}</div>`
      : `<p class="small">Asks for: <b>${e(on.join(', ') || 'nothing')}</b> · <button type="button" class="link" data-do="ask">change</button></p>`;
    PT.does(box, { ask: () => { d.asks = true; asks(); } });
    PT.onChip(box, (n) => { const l = rights(); d.rights = l.includes(n) ? l.filter((x) => x !== n) : [...l, n]; asks(); changed(); });
  };
  const text = (sel, f, label, o = {}) => PT.field(at(el, sel), { id: `up${f}`, label, d, f, changed, check: async (v) => tooLong(f, v), next: () => ft.go(), ...o });
  const pic = (sel, f, o) => PT.picture(at(el, sel), { id: `upf${f}`, d, f, max, typed: (x) => MF.typed(x, net), changed, ...o });
  const play = pic('.pf', 'play', { label: app ? 'The new page' : 'Your app', title: 'Drop the HTML file here', only: 'html', accept: 'text/html,.html,.htm', mine: () => MF.mine('html', net), note: `One HTML file with everything in it, up to ${PT.size(max)}.`, changed: (p) => { if (p?.data && !app) read(p); changed(); } });
  const nm = app ? null : text('.nf', 'name', 'Name', { empty: 'The app needs a name.', next: () => at(el, '#upabout').focus(), checked: asks, check: async (v) => {
    old = null;
    const long = tooLong('name', v);
    if (long) return long;
    const to = ip(), x = (await ST.mb(net, 'mb_apps', [to.tld, to.ip])).find((y) => y.name.toLowerCase() === line(v).toLowerCase());
    if (x && line(at(el, '#upname')?.value).toLowerCase() === x.name.toLowerCase()) old = x;
    return x ? { ok: `This becomes a new version of your “${x.name}”. What you leave empty stays as it is.` } : '';
  } });
  const ab = text('.bf', 'about', 'Description', { rows: 2 });
  text('.vf', 'version', 'Version', { hint: 'e.g. 1.0' });
  text('.gf', 'genre', 'Genre', { hint: 'e.g. Puzzle' });
  text('.lf', 'players', 'Players', { hint: 'e.g. 1-4' });
  pic('.cf', 'cover', { label: 'Cover', title: 'Drop a picture here', only: 'image', accept: 'image/*', mine: () => MF.mine('image', net) });
  pic('.if', 'icon', { label: 'Icon', title: 'Drop a small picture here', only: 'image', accept: 'image/*', mine: () => MF.mine('image', net) });
  /** Titel und Beschreibung aus der Datei, wo noch nichts Eigenes steht */
  function read(p) {
    const got = inside(p.data);
    for (const [f, x] of [['name', nm], ['about', ab]]) if (got[f] && (!d[f] || d[f] === d.got?.[f])) x.set(got[f]);
    d.got = got;
  }
  asks();
  const sel = at(el, '#upip');
  if (sel) sel.onchange = () => { d.ip = sel.value; nm.look(0); changed(); };
  const name = () => (app ? app.name : line(d.name));
  ft = PT.foot(at(el, '.ft'), { id: 'upgo', net, d, by: X.acct(), it: 'It is there', button: () => (app ? `Publish ${d.version ? `version ${line(d.version)}` : 'the new version'}` : `Publish ${name() ? `“${name()}”` : ''}`.trim()),
    make: async (still) => {
      if (!d.play) { if (still) return null; throw play.missing('Choose the page of your app first: one HTML file.'); }
      if (!app) await nm.good(still);
      const to = ip(), was = app || old, bad = ['about', 'version', 'genre', 'players'].map((f) => tooLong(f, d[f])).find(Boolean);
      if (bad) { if (!still) more.open = true; throw new Error(bad); }
      if (!still && !((await ST.mb(net, 'mb_owner', [ST.senderOn(net, X.acct())]))?.ips || []).some((x) => keyOf(x) === keyOf(to))) throw new Error(`${full(to)} is not yours any more.`);
      const keep = (f) => line(d[f]) || (app ? '' : old?.[f] || ''), files = [['play', 'the page'], ['cover', 'the cover'], ['icon', 'the icon']].filter(([f]) => d[f]?.data);
      const idOf = (f) => (d[f]?.data ? ST.ref(f) : d[f]?.id || (app ? '' : old?.[f] || '')), key = `app ${keyOf(to)} ${name().toLowerCase()}`, v = keep('version');
      return { steps: [...files.map(([f]) => ({ id: f, loose: true, cmd: { cmd: 'inscribe', mime: d[f].mime, name: d[f].name, data: d[f].data } })),
        { cmd: { cmd: 'app', tld: to.tld, ip: to.ip, name: name(), about: keep('about'), version: v, genre: keep('genre'), players: keep('players'), play: idOf('play'), cover: idOf('cover'), icon: idOf('icon'), rights: MB.rightsBits(rights()) } }],
      what: `Publish “${name()}”?`, ok: 'Publish', lines: [['On', full(to)], ...(v ? [['Version', v]] : []), ...(files.length ? [['Files', files.map(([f, t]) => `${t} (${PT.size(d[f].data.length)})`).join(', ')]] : []), ['Asks for', rights().join(', ') || 'nothing'],
        ...(was ? [['Replaces', `the version so far${was.version ? ` (${was.version})` : ''}`]] : [])], log: { kind: 'app', text: `Publish “${name()}”`, item: key, ...(was ? {} : { fresh: name() }) } };
    }, sent: () => { delete s.d[app ? 'version' : 'app']; sent?.(); } });
}

/** Im Bereich Apps: erst die Kette, dann das Formular. `back`: was "Back" tut (zurueck zu den Details, E12) */
export function draw(el, pick, { back = null, sent = null } = {}) {
  el.innerHTML = `<div class="box" id="upbox">${back ? '<button type="button" class="link" id="upback">‹ Back to the details</button>' : ''}<h2>New app <span class="hx">MoonBrix</span></h2>
    <label for="upc">Chain</label><select id="upc">${CHAINS.map((k) => `<option value="${k}"${k === pick ? ' selected' : ''}>${e(ST.nameOf(k))}</option>`).join('')}</select><div class="fo"></div></div>`;
  const sel = at(el, '#upc'), box = at(el, '.fo');
  let turn = 0;
  const show = async () => {
    const net = sel.value, n = ++turn, off = () => n !== turn || !box.isConnected;
    box.innerHTML = '<p class="muted">Loading …</p>';
    try {
      if (!await X.unlock(box)) return;
      await X.loadParams();
      const me = ST.senderOn(net, X.acct()), ips = (await ST.mb(net, 'mb_owner', [me]))?.ips || [];
      if (off()) return;
      if (ips.length) { box.innerHTML = '<div></div>'; form(box.firstChild, { net, ips, s: PT.spot(`apps ${net} ${me}`), sent: () => { show(); sent?.(net); } }); return; }
      box.innerHTML = PT.empty(`An app lives on one of your names, and you have none on ${ST.nameOf(net)} yet.`, 'Get a name', 'name');
      PT.does(box, { name: () => X.names(net) });
    } catch (err) { if (!off()) box.innerHTML = `<p class="msg err" role="alert">${e(K.say(err.message))}</p>`; }
  };
  sel.onchange = show;
  if (back) at(el, '#upback').onclick = back;
  return show();
}
