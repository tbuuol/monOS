// MoonBrix: Dateien (Paket 6, Plan /state/log/website-plan-2026-12-26.md, D19 und D20). "All files" ist, was dieses Wallet eingeschrieben hat;
// daneben stehen die Ordner je Name. Hochladen schreibt ein und traegt ein: eine Karte, ein Block (steps.js). Sender ist immer Account 1.
//
// Eine Datei auf der Kette aendert sich nie. In einem Ordner liegt nur ein Eintrag, der auf sie zeigt: den kann man umbenennen, verschieben und
// loeschen. Auch NFTs und Apps nehmen ihre Bilder von hier.
import * as KIT from './kit.js?v=6';
import * as ST from './steps.js?v=3';
import * as BF from './bigfile.js?v=3';
import * as PT from './parts.js?v=3';

let X = null, H = null;   // Helfer aus app.js und mbtools.js
export function setup(x, h) { X = x; H = h; }
/** Beim Abmelden */
export function forget() { metas.clear(); }
const e = (v) => X.esc(v), at = (el, s) => el.querySelector(s);
const bytes = (t) => new TextEncoder().encode(t).length, HEX = /^[0-9a-f]{64}$/, INSC = /^[0-9a-f]{64}i\d{1,6}$/;
const url = (id) => `/content/${id}`;
const ordHere = (net) => ['ltc', 'ltctest', 'btctest'].includes(net);   // hier gibt es auch Inschriften nach Ordinals

// ------------------------------------------------------------------ Was eine Nummer zeigt
const metas = new Map();   // "Kette Nummer" -> Promise auf {name, mime, size} oder null
/** Name, Art und Groesse einer Inschrift; null: die gibt es (noch) nicht */
export function meta(id, net = H.net()) {
  const k = `${net} ${id}`;
  if (!metas.has(k)) {
    const p = HEX.test(id) ? H.on(net, 'mb_inscription', [id, false]) : INSC.test(id) && ordHere(net) ? X.api('/api/ord/content', { chain: net, id }).then((c) => ({ name: '', mime: c.content_type, size: c.size })) : Promise.resolve(null);
    metas.set(k, p);
    p.then((x) => { if (!x) metas.delete(k); }, () => metas.delete(k));
  }
  return metas.get(k);
}
/** Fuer ein kleines Bild (parts.js thumbs) */
export async function small(id) {
  const m = await meta(id);
  if (!m) return null;
  if (/^image\//i.test(m.mime)) return { mime: m.mime, pic: url(id) };
  if (/^text\/(?!html)|json$/i.test(String(m.mime).split(';')[0]) && m.size <= 20000) return { mime: m.mime, text: await (await fetch(url(id))).text() };
  return { mime: m.mime };
}
/** Gross in `el` zeigen -> false: diese Inschrift gibt es nicht */
export async function show(el, id) {
  const m = await meta(id);
  if (!m) { el.innerHTML = '<p class="muted small">This file is not on the chain (yet).</p>'; return false; }
  await PT.view(el, { ...m, url: url(id) });
  return true;
}
const pickable = (x) => ({ id: x.id, name: x.name, mime: x.mime, pic: /^image\//i.test(x.mime) ? url(x.id) : '', url: url(x.id) });
/** Die neuesten eigenen Dateien zum Anklicken; `kind`: image, html … (Explorer der Box) */
export const mine = async (kind = '', net = H.net()) => (await H.xapi(`inscriptions?by=${H.addrOn(net)}${kind ? `&kind=${kind}` : ''}`, net)).inscriptions.map(pickable);
const NUMBER = 'The number of an inscription has 64 characters: 0–9 and a–f.';
/** Eine getippte Nummer: eine Datei von MoonBrix */
export async function typed(raw, net = H.net()) {
  const m = HEX.test(raw) ? await meta(raw, net) : null;
  if (!m) throw new Error(HEX.test(raw) ? `There is no such file on ${ST.nameOf(net)}.` : NUMBER);
  return pickable({ id: raw, ...m });
}
/** Fuer das Bild eines NFTs geht auch eine Inschrift nach Ordinals */
export async function typedAny(raw) {
  if (!HEX.test(raw) && !INSC.test(raw)) throw new Error(NUMBER);
  const m = HEX.test(raw) ? await meta(raw) : null, ord = HEX.test(raw) ? `${raw}i0` : raw;
  if (m) return pickable({ id: raw, ...m });
  const o = await meta(ord).catch(() => null);
  if (!o) throw new Error(`There is no such inscription on ${H.name()}.`);
  return pickable({ id: ord, ...o });
}

// ------------------------------------------------------------------ Der Reiter
const up = (p) => (p.includes('/') ? p.slice(0, p.lastIndexOf('/')) : ''), base = (p) => p.slice(p.lastIndexOf('/') + 1), join = (d, n) => (d ? `${d}/${n}` : n);
const isImage = (x) => /^image\//i.test(x.mime || '');
export async function files(v, a) {
  const s = H.spot('files'), ips = (await H.mb('mb_owner', [H.main()]))?.ips || [];
  if (s.tab && !ips.some((x) => H.ipKey(x) === s.tab)) { s.tab = ''; s.dir = ''; }
  v.innerHTML = `${PT.chips([['', 'All files'], ...ips.map((x) => [H.ipKey(x), H.full(x)])], s.tab || '', 'files')}<div class="in"><p class="muted">Loading …</p></div>`;
  PT.onChip(v, (k) => { Object.assign(s, { tab: k, dir: '', sel: '', act: '' }); H.again(); });
  const ip = ips.find((x) => H.ipKey(x) === s.tab), go = await (ip ? folder(at(v, '.in'), a, s, ip) : all(at(v, '.in'), a, s, ips));
  PT.thumbs(v, `mb ${H.net()}`, small);
  return go;
}
/** Uploads, die noch auf ihren Block warten: [{title, path (in einem Ordner)}] */
const onWay = (key) => H.coming(key ? `file ${key} ` : 'insc ').map((w) => ({ ...w, path: key ? w.item.slice(6 + key.length) : '' }));

async function all(v, a, s, ips) {
  let l = [], total = 0, why = '';
  try {
    const got = await Promise.all(Array.from({ length: s.pages || 1 }, (_, i) => H.xapi(`inscriptions?by=${H.main()}&page=${i + 1}`)));
    l = got.flatMap((x) => x.inscriptions); total = got[0].total;
    H.count({ files: total });
  } catch (err) { why = err.message; }
  const wait = [...onWay(''), ...H.coming('file ')].filter((w) => !l.some((x) => x.id === w.txid));
  v.innerHTML = `<h2>Your files${total ? ` <span class="hx">${e(KIT.fmt(total))}</span>` : ''}</h2><div class="plist">${PT.plus('New file', 'Drop a file here or click')}${wait.map((w) => PT.coming(w.title)).join('')}
    ${l.map((x) => PT.row({ key: x.id, title: x.name || 'without a name', sub: e([x.size ? PT.size(x.size) : '', x.mime.split(';')[0]].filter(Boolean).join(' · ')), thumb: x.id, side: PT.arrow(H.href(`inscription/${x.id}`)) })).join('')}</div>
    ${why ? `<p class="msg wait">Your files cannot be listed right now: ${e(KIT.say(why))}</p>` : ''}${total > l.length ? PT.MORE : ''}`;
  const more = at(v, '[data-more]');
  if (more) more.onclick = () => { s.pages = (s.pages || 1) + 1; more.disabled = true; H.again(); };
  dropTile(v, s, () => go(''));
  const go = await PT.picks(v, a, s, (k, got) => {
    if (!k) { a.innerHTML = `${PT.head('New file')}<div class="fo"></div>${ips.length ? '' : '<p class="muted small">With a name of your own you can also sort your files into folders.</p>'}`; upload(at(a, '.fo'), s, null, []); return true; }
    const x = l.find((y) => y.id === k) || (got && { ...got, id: k, block: got.h }), own = !x?.sender || x.sender === H.main();   // aus dem Explorer (LW6) auch fremde
    if (!x) return PT.lost(a, s, k, 'File', `There is no such file on ${H.name()}.`);
    a.innerHTML = `${PT.head(x.name || 'without a name')}<div class="shot" data-keep="${e(`file ${H.net()} ${k}`)}"></div><div class="kv"><b>Type</b><span class="brk">${e(x.mime)}</span>${x.size ? `<b>Size</b><span>${e(PT.size(x.size))}</span>` : ''}
      <b>In block</b><span>${e(KIT.fmt(x.block))}</span><b>Number</b><span class="mono brk small">${H.xa(`inscription/${k}`, e(k))}</span>${own ? '' : `<b>Uploaded by</b><span class="brk">${H.xa(`address/${x.sender}`, e(X.nameOf(x.sender) || PT.short(x.sender)))}</span>`}</div>${own ? '' : '<p class="muted small">Someone else put this file on the chain: you can look at it, but not change it.</p>'}<div class="dd"></div>`;
    show(at(a, '.shot'), k).catch(() => {});
    if (!own) return true;
    const take = (sub, form, f, change) => () => H.go(sub, '', (y) => { change?.(y); PT.draft(y, form)[f] = pickable(x); });
    PT.deeds(at(a, '.dd'), s, [isImage(x) && { k: 'nft', t: 'Make it an NFT', run: take('nft', 'new', 'pic') }, ips.length && { k: 'dir', t: 'Put in a folder', run: take('files', 'up', 'file', (y) => { y.tab = H.ipKey(ips[0]); y.dir = ''; }) }]);
    return true;
  }, (k) => (s.asked === k && !l.some((y) => y.id === k) ? H.mb('mb_inscription', [k, false]) : null));
  return go;
}
/** Eine Datei, die jemand auf "+" zieht, steht gleich im Formular */
function dropTile(v, s, open) {
  PT.dropOn(at(v, '.new'), (l) => { if (!l.length) return; Object.assign(PT.draft(s, 'up'), { file: null, fileMore: l }); open(); });
}

async function folder(v, a, s, ip) {
  const key = H.ipKey(ip), list = await H.mb('mb_files', [ip.tld, ip.ip]) || [];
  if (s.dir && !list.some((f) => f.path === s.dir && !f.file)) s.dir = '';
  const dir = s.dir || '', busy = (p) => H.fate('files', `file ${key} ${p}`)?.busy, by = (x, y) => !!x.file - !!y.file || base(x.path).localeCompare(base(y.path)), here = list.filter((f) => up(f.path) === dir).sort(by);
  const wait = onWay(key).filter((w) => up(w.path) === dir && !list.some((f) => f.path === w.path)), steps = dir ? dir.split('/') : [], open = (p) => { Object.assign(s, { dir: p, sel: '', act: '' }); H.again(); };
  v.innerHTML = `<p class="crumbs"><button type="button" class="link" data-dir=""${dir ? '' : ' disabled'}>${e(H.full(ip))}</button>${steps.map((x, i) => ` / <button type="button" class="link" data-dir="${e(steps.slice(0, i + 1).join('/'))}"${i === steps.length - 1 ? ' disabled' : ''}>${e(x)}</button>`).join('')}</p>
    <div class="plist">${PT.plus('Upload here', 'Drop a file here or click')}${wait.map((w) => PT.coming(w.title)).join('')}${here.map((f) => (f.file
    ? PT.row({ key: f.path, title: base(f.path), sub: busy(f.path) ? '<span class="going">sending …</span>' : '', thumb: f.file, side: PT.arrow(H.href(`inscription/${f.file}`)) })
    : `<div class="pick" data-dir="${e(f.path)}" role="button" tabindex="0"><span class="tp"><span class="ts" aria-hidden="true">▤</span></span><span class="pw"><b>${e(base(f.path))}</b><small>${busy(f.path) ? '<span class="going">sending …</span>' : inside(list, f.path)}</small></span><span aria-hidden="true">›</span></div>`)).join('')}</div>`;
  v.querySelectorAll('[data-dir]').forEach((x) => { x.onclick = () => open(x.dataset.dir); x.onkeydown = (ev) => { if (x.tagName !== 'BUTTON' && (ev.key === 'Enter' || ev.key === ' ')) { ev.preventDefault(); ev.stopPropagation(); open(x.dataset.dir); } }; });
  const go = await PT.picks(v, a, s, (k) => {
    if (!k) {
      a.innerHTML = `${PT.head(dir ? base(dir) : H.full(ip), dir ? `in ${H.full(ip)}` : 'its files')}${dir && busy(dir) ? PT.fateLine(H.net(), H.fate('files', `file ${key} ${dir}`)) : ''}<div class="dd"></div>`;
      PT.deeds(at(a, '.dd'), s, [{ k: 'up', t: 'Upload', draw: (el) => upload(el, s, ip, list) }, { k: 'dir', t: 'New folder', draw: (el) => newFolder(el, s, ip, list) }, ...(dir && !busy(dir) ? entry(s, ip, list, { path: dir }) : [])]);
      return true;
    }
    const f = list.find((x) => x.path === k && x.file), p = H.fate('files', `file ${key} ${k}`);
    if (!f) return PT.gone(a, H.net(), p, base(k));
    a.innerHTML = `${PT.head(base(k), up(k) ? `in ${up(k)}` : '')}<div class="shot" data-keep="${e(`file ${H.net()} ${f.file}`)}"></div><div class="kv"><b>Path</b><span class="brk">${e(`${H.full(ip)}/${k}`)}</span><b>Shows</b><span class="mono brk small">${H.xa(`inscription/${f.file}`, e(f.file))}</span></div>${p?.busy ? PT.fateLine(H.net(), p) : ''}<div class="dd"></div>`;
    show(at(a, '.shot'), f.file).catch(() => {});
    if (!p?.busy) PT.deeds(at(a, '.dd'), s, entry(s, ip, list, f));
    return true;
  });
  dropTile(v, s, () => { s.act = 'up'; go(''); });
  return go;
}
const inside = (list, p) => { const n = list.filter((f) => f.path.startsWith(`${p}/`)).length; return n ? `${H.times(n, 'thing')} inside` : 'empty'; };

/** Ein Name in einem Ordner: '' (gut) oder ein Satz */
function nameBad(n, list, dir) {
  if (n.includes('/')) return 'A name has no slash. Open the folder first, then upload.';
  if (bytes(n) > 64) return 'At most 64 letters.';
  if (bytes(join(dir, n)) > 255) return 'This path is too long.';
  if (/[\u0000-\u001f\u007f-\u009f]/.test(n)) return 'This name has letters that cannot be used.';
  return list.some((f) => f.path === join(dir, n)) ? `${n} exists here already. Take another name.` : '';
}
/** Eine Datei hochladen; `ip`: gleich in den offenen Ordner, sonst nur einschreiben */
function upload(el, s, ip, list) {
  const d = PT.draft(s, 'up'), n = H.net(), dir = ip ? s.dir || '' : '', key = ip && H.ipKey(ip);
  el.innerHTML = `<div class="pf"></div><div class="mo"></div><div class="ft"></div>`;
  let ft = null, nf = null;
  const named = () => (d.as && d.for === d.file?.name ? d.as : (d.file?.name || '').replaceAll('/', '-')).trim();
  const more = () => {   // der Name im Ordner; meist bleibt er zu
    if (!ip || !d.file) { at(el, '.mo').innerHTML = ''; nf = null; return; }
    const now = named();
    at(el, '.mo').innerHTML = PT.extra('<div class="nf"></div>', !!nameBad(now, list, dir) || !now, `Goes to ${H.full(ip)}/${join(dir, now || '…')}`);
    Object.assign(d, { as: now, for: d.file.name });
    nf = PT.field(at(el, '.nf'), { id: 'fas', label: 'Name in the folder', d, f: 'as', empty: 'The file needs a name here.', check: async (x) => nameBad(x, list, dir), next: () => ft.go(),
      changed: () => { at(el, '.mo summary').textContent = `Goes to ${H.full(ip)}/${join(dir, nf.value() || '…')}`; ft?.changed(); } });
  };
  const pic = PT.picture(at(el, '.pf'), { id: 'ff', d, f: 'file', title: 'Drop a file here', max: BF.fileMax(n), many: true, changed: () => { more(); ft?.changed(); }, ...(ip ? { mine: () => mine(), typed } : {}),
    note: ip ? '' : `Pictures, web pages, music, anything up to ${PT.size(BF.fileMax(n))}. It stays on ${e(H.name())} for ever.` });
  more();
  ft = PT.foot(at(el, '.ft'), { id: 'ffgo', net: n, d, by: X.acct(), button: () => (d.file ? `Upload ${d.file.name || 'this file'}` : 'Upload'), it: 'It is on the chain',
    make: async (still) => {
      const f = d.file;
      if (!f) { if (still) return null; throw pic.missing('Choose a file first.'); }
      const as = ip ? await nf.good(still) : f.name, path = join(dir, as), file = [['File', [f.name, f.mime.split(';')[0], f.data && PT.size(f.data.length)].filter(Boolean).join(', ')]];
      const put = f.data ? [{ id: 'f', cmd: { cmd: 'inscribe', mime: f.mime, name: f.name, data: f.data } }] : [];
      if (!ip) return { steps: put, what: `Upload ${f.name}?`, lines: file, ok: 'Upload', log: { item: `insc ${f.name}`, fresh: f.name } };
      return { steps: [...put, { cmd: { cmd: 'file', tld: ip.tld, ip: ip.ip, path, id: f.data ? ST.ref('f') : f.id } }], what: `Upload ${as} to ${H.full(ip)}?`, lines: [...file, ['Goes to', `${H.full(ip)}/${path}`]], ok: 'Upload', log: { item: `file ${key} ${path}`, fresh: as } };
    }, sent: () => { Object.assign(d, { file: null, as: '', for: '' }); H.redraw('files'); } });
}
function newFolder(el, s, ip, list) {
  const d = PT.draft(s, 'dir'), dir = s.dir || '';
  el.innerHTML = '<div class="nf"></div><div class="ft"></div>';
  let ft = null;
  const f = PT.field(at(el, '.nf'), { id: 'fd', label: 'Name of the folder', d, f: 'name', empty: 'The folder needs a name.', check: async (x) => nameBad(x, list, dir), changed: () => ft?.changed(), next: () => ft.go() });
  ft = PT.foot(at(el, '.ft'), { id: 'fdgo', net: H.net(), d, by: X.acct(), it: 'It is there', button: () => (f.value() ? `New folder ${f.value()}` : 'New folder'),
    make: async (still) => {
      const n = await f.good(still), path = join(dir, n);
      return { steps: [{ cmd: { cmd: 'folder', tld: ip.tld, ip: ip.ip, path } }], what: `New folder ${n}?`, lines: [['In', `${H.full(ip)}${dir ? `/${dir}` : ''}`]], log: { item: `file ${H.ipKey(ip)} ${path}`, fresh: n } };
    }, sent: () => { delete s.d.dir; H.redraw('files'); } });
}
/** Rename, Move, Delete fuer eine Datei oder einen Ordner */
function entry(s, ip, list, x) {
  const p = x.path, dir = up(p), n = base(p), item = `file ${H.ipKey(ip)} ${p}`, on = { tld: ip.tld, ip: ip.ip, path: p }, net = H.net();
  const what = x.file ? n : `the folder ${n}`, along = x.file ? [] : [['Goes along', inside(list, p) === 'empty' ? 'nothing, it is empty' : inside(list, p).replace(' inside', '')]];
  const form = (el, o) => PT.foot(at(el, '.ft'), { net, by: X.acct(), ...o });
  return [{ k: 'name', t: 'Rename', draw: (el) => {
    const d = PT.draft(s, 'name', p);
    d.name ??= n;
    el.innerHTML = '<div class="nf"></div><div class="ft"></div>';
    let ft = null;
    const f = PT.field(at(el, '.nf'), { id: 'fn', label: 'New name', d, f: 'name', empty: 'It needs a name.', check: async (y) => (y === n ? '' : nameBad(y, list, dir)), changed: () => ft?.changed(), next: () => ft.go() });
    ft = form(el, { id: 'fngo', d, button: () => `Rename to ${f.value() || '…'}`, make: async (still) => {
      const y = await f.good(still);
      if (y === n) { if (still) return null; throw new Error('This is its name already.'); }
      return { steps: [{ cmd: { cmd: 'move', ...on, dest: join(dir, y) } }], what: `Rename ${what} to ${y}?`, lines: along, log: { item } };
    }, sent: () => { delete s.d.name; H.redraw('files'); } });
  } }, { k: 'move', t: 'Move', draw: (el) => {
    const to = ['', ...list.filter((f) => !f.file && f.path !== p && !f.path.startsWith(`${p}/`)).map((f) => f.path)].filter((q) => q !== dir).sort();
    if (!to.length) { el.innerHTML = '<p class="muted">There is no other folder yet. Make one first.</p>'; return; }
    const d = PT.draft(s, 'move', p);
    if (!to.includes(d.to)) [d.to] = to;
    el.innerHTML = `<label for="fm">Into</label><select id="fm">${to.map((q) => `<option value="${e(q)}"${q === d.to ? ' selected' : ''}>${e(q || `${H.full(ip)} (top)`)}</option>`).join('')}</select><div class="ft"></div>`;
    const ft = form(el, { id: 'fmgo', d, button: () => `Move to ${d.to || H.full(ip)}`, make: async () => {
      const bad = nameBad(n, list, d.to);
      if (bad) throw new Error(bad);
      return { steps: [{ cmd: { cmd: 'move', ...on, dest: join(d.to, n) } }], what: `Move ${what}?`, lines: [['Into', `${H.full(ip)}/${join(d.to, n)}`], ...along], log: { item, goes: true } };
    }, sent: () => { delete s.d.move; if (!x.file) s.dir = up(s.dir); s.sel = ''; H.redraw('files'); } });
    at(el, '#fm').onchange = (ev) => { d.to = ev.target.value; ft.changed(); };
  } }, { k: 'del', t: 'Delete', draw: (el) => {
    el.innerHTML = `<p class="muted small">${x.file ? 'Only the entry goes. The file itself stays on the chain, and you find it in “All files”.' : 'The folder goes with everything in it. The files themselves stay on the chain.'}</p><div class="ft"></div>`;
    form(el, { id: 'fxgo', d: PT.draft(s, 'del', p), button: () => `Delete ${what}`, make: async () => ({ steps: [{ cmd: { cmd: x.file ? 'fileDelete' : 'folderDelete', ...on } }], what: `Delete ${what}?`, lines: along, ok: 'Delete', log: { item, goes: true } }),
      sent: () => { if (!x.file) s.dir = up(s.dir); s.sel = ''; H.redraw('files'); } });
  } }];
}
