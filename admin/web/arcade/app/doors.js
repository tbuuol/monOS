// Die uebrigen Fragen einer App an ihr Fenster (Apps-Plan Schritt 8), Formen wie bei arcade-v1 (appwindow.js):
//   svc     arcade.svc: Dienste anderer Arcades finden und fragen; je Fenster und Dienst einmal eine Karte
//   llm     arcade.llm: KI-Modelle anderer Arcades (Dienst "models"), bezahlt aus Guthaben beim Anbieter
//   node    arcade.node: versiegelte Nachrichten von Seite zu Seite, auf der ARCADE-Chain
//   apps    arcade.apps: eine andere App oeffnen
//   theme   arcade.theme: die Farben dieser Arcade
//   owner   arcade.owner: ist der Spieler der Urheber dieser App; Senden mit derselben Karte wie sonst
//   files   arcade.files: eine Datei als Download speichern
//   folder  arcade.folder: ein Ordner auf dem Geraet des Spielers, nur wo der Browser das kann
// Hier haelt nur dieses Fenster etwas fest (im Speicher); beim Schliessen ist alles vergessen. Ausnahme: an wen eine App
// schon schrieb (arcade.node), versiegelt mit dem Messenger-Schluessel des Spielers, in diesem Browser.
const HEX64 = /^[0-9a-f]{64}$/;
const DAY = 86400;
const now = () => Math.floor(Date.now() / 1000);
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const clip = (s, n) => String(s ?? '').replace(/[\u0000-\u001f\u007f\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, ' ').slice(0, n);

export function makeDoors(X) {
  const app = () => X.app().name || 'This app';
  /** Eine Karte zur Zeit; Nein heisst fuer die App "Cancelled." wie bei v1 */
  async function yes(title, lines, ok, key) {
    const v = await X.one(() => (key && X.account() ? X.keyCard(title, lines, ok, 'No') : X.card(title, lines, ok, 'No')));
    if (!v) throw new Error('Cancelled.');
    return v;
  }

  // ---------------------------------------------------------------- Dienste
  const may = {};              // Dienst -> true oder die offene Frage
  const grants = new Map();    // "Dienst Arcade" -> {address, expires, sig}
  const named = {};
  async function svcMay(service, title, lines) {
    if (may[service] === true) return;
    may[service] ??= yes(title || `Let ${app()} use ${service} at other arcades?`, lines || [
      X.account() ? `${app()} asks to send requests to ${service} services on the mesh in your name (your ARCADE address), so a seller can charge them to the credit you bought there.`
        : `${app()} asks to send requests to ${service} services on the mesh. You are a guest here: they are asked without a name.`,
      'It cannot move your coins or buy credit without asking.'], 'Allow', true);
    try { await may[service]; may[service] = true; } catch (e) { delete may[service]; throw e; }
  }
  /** "Diese Fragen kommen von mir": gilt einen Tag, fuer genau diesen Dienst bei genau dieser Arcade */
  async function grantFor(service, to) {
    if (!X.account()) return null;
    const k = `${service} ${to}`, had = grants.get(k);
    if (had && had.expires > now() + 1500) return had;
    const { C, key, address } = await X.arcadeKey(), expires = now() + DAY;
    const g = { address, expires, sig: C.signMessage(key.priv, `arcade-svc grant ${service} ${to} ${address} ${expires}`) };
    grants.set(k, g);
    return g;
  }
  async function svcAsk(to, service, body, timeout) {
    const grant = await grantFor(service, to);
    const { ask } = await X.post('/rt/svc/ask', { page: X.page(), to, service, body: body ?? {}, grant, timeout: Math.min(1200, Math.max(1, Number(timeout) || 600)) });
    const answers = [];
    let size = 0, bad = 0;
    for (;;) {
      let r;
      try { r = await X.get(`/rt/svc/answers?ask=${ask}&wait=25`); bad = 0; }
      catch (e) { if (e.status === 404 || ++bad > 4) throw new Error('the connection to this arcade broke: try again'); await pause(1500); continue; }
      if (r.from !== answers.length) throw new Error('a part of the answer was lost on the way: try again');
      for (const a of r.answers) { answers.push(a); size += (a.blob || '').length; }
      if (size > 90e6) { X.post('/rt/svc/stop', { ask }).catch(() => {}); throw new Error('more than 64 MiB of answers'); }
      if (r.error) throw new Error(r.error);
      if (r.over) return { last: r.last ?? null, answers };
    }
  }
  const offersOf = async (service) => (await X.get(`/rt/svc/offers?service=${service}`)).offers || [];

  // ---------------------------------------------------------------- KI-Modelle (v1 arcade-models: buyer.rs)
  // Fragen, Guthaben und Zahlung gehen direkt an den Anbieter; ein Hilfsprogramm auf der Box gibt es dafuer nicht.
  const coins = (u) => Number(u || 0) / 1e8;
  const credit = {};           // Anbieter -> tARC, soweit dieses Fenster es weiss
  const isChat = (m) => !m.kind || m.kind === 'chat';
  const price = (m) => Number(m.in || 0) + Number(m.out || 0);
  const modelOffers = async () => (await offersOf('models')).filter((o) => o.offer && Array.isArray(o.offer.models) && o.offer.models.length);
  async function sellerOf(name) {
    const s = String(name || '').trim().replace(/^@/, '').toLowerCase();
    if (!s) throw new Error('seller: a node id or @tag');
    if (HEX64.test(s)) return s;
    const o = (await modelOffers()).find((x) => x.tag === s || (s.length >= 8 && x.arcade.startsWith(s)));
    if (!o) throw new Error(`no seller ${clip(s, 40)} on offer now`);
    return o.arcade;
  }
  const FIELDS = ['max_tokens', 'max_completion_tokens', 'temperature', 'top_p', 'stop', 'tools', 'tool_choice', 'response_format', 'seed'];
  async function chatAt(req) {
    if (!Array.isArray(req.messages) || !req.messages.length) throw new Error('messages: 1 to 2000 of them');
    let seller = null, model = String(req.model || '');
    if (req.seller) {
      seller = await sellerOf(req.seller);
      if (!model) model = ((await modelOffers()).find((o) => o.arcade === seller)?.offer.models.find(isChat) || {}).id || '';
    } else {
      // ohne Anbieter: einer mit Guthaben, sonst einer umsonst, sonst der billigste
      const l = (await modelOffers()).filter((o) => !o.out_of_reach).flatMap((o) => o.offer.models.filter((m) => isChat(m) && (!model || m.id === model)).map((m) => ({ s: o.arcade, m })));
      if (!l.length) throw new Error(model ? `no seller offers ${clip(model, 80)} now` : 'no seller offers a model now');
      l.sort((a, b) => ((credit[b.s] || 0) > 0) - ((credit[a.s] || 0) > 0) || price(a.m) - price(b.m));
      seller = l[0].s; model = l[0].m.id;
    }
    const body = { model, messages: req.messages };
    for (const k of FIELDS) if (req[k] !== undefined) body[k] = req[k];
    const r = await svcAsk(seller, 'models', { what: 'chat', body }, 600);
    let content = '', reasoning = '';
    for (const a of r.answers) for (const c of (a.ev && a.ev.choices) || []) {
      const d = c.delta || {};
      content += d.content || ''; reasoning += d.reasoning_content || d.reasoning || '';
    }
    const end = (r.last && r.last.arcade) || {};
    if (typeof end.left === 'number') credit[seller] = end.left;
    return { content, reasoning, seller, model, usage: end.usage, cost: end.cost, left: end.left, first_ms: end.first_ms, ms: end.ms };
  }
  const sellerSays = async (seller, body) => (await svcAsk(seller, 'models', body, 120)).last || {};
  /** Guthaben kaufen: der Anbieter nennt Adresse und Vermerk, die Karte zeigt beides, danach erfaehrt er die txid */
  async function buyAt(b) {
    const amount = Number(b.amount);
    if (!(amount >= 0.01 && amount <= 100000)) throw new Error('amount: 0.01 to 100000 ARCADE');
    const seller = await sellerOf(b.seller), said = await sellerSays(seller, { what: 'balance' });
    const to = String(said.pay_to || ''), memo = String(said.memo || '');
    if (to.length < 20 || to.length > 64) throw new Error('that seller has no ARCADE address');
    if (!memo.startsWith('arcade-models ') || memo.length > 80) throw new Error('that seller named no memo');
    const who = (await modelOffers()).find((o) => o.arcade === seller);
    // zwischen Zahlung und Meldung darf dieses Fenster nicht zugehen: sonst ist bezahlt, aber nichts gutgeschrieben
    const end = X.begin('Buying credit …');
    try {
      const paid = await X.payCredit({ to, amount: amount.toFixed(8), memo, label: `credit for AI models at ${who && who.tag ? `@${clip(who.tag, 32)}` : `arcade ${seller.slice(0, 8)}`}` });
      const told = await sellerSays(seller, { what: 'paid', txid: paid.txid }).then(() => true, () => false);
      return { txid: paid.txid, fee: coins(paid.fee), paid: amount, pay_to: to, told, note: 'credited once the payment is in a block (about 2.5 minutes)' };
    } finally { end(); }
  }
  const MODEL_OPS = {
    offers: async () => (await modelOffers()).map((o) => ({ seller: o.arcade, here: false, tag: o.tag, name: o.name, linked: o.linked, out_of_reach: o.out_of_reach, at: o.at, pay_to: o.pay_to,
      max_out: o.offer.max_out, at_once: o.offer.at_once, refunds: o.offer.refunds, busy: o.offer.busy, credit: credit[o.arcade] ?? null,
      models: o.offer.models.map((m) => ({ ...m, in: coins(m.in), out: coins(m.out), second: coins(m.second), free: !m.in && !m.out && !m.second, kind: m.kind || 'chat', state: m.state || 'unknown' })) })),
    chat_at: chatAt,
    buy: buyAt,
    balance_at: async (b) => { const s = await sellerOf(b.seller), v = await sellerSays(s, { what: 'balance' }); if (typeof v.credit === 'number') credit[s] = v.credit; return v; },
    refund_from: async (b) => { const s = await sellerOf(b.seller), v = await sellerSays(s, { what: 'refund' }); credit[s] = 0; return v; },
  };

  async function svc(m) {
    const service = String(m.service || (m.op === 'allowance' || m.op === 'ask_allowance' ? 'models' : ''));
    if (!/^[a-z0-9-]{1,32}$/.test(service)) throw new Error('service: 1-32 of a-z, 0-9 and -');
    if (m.op === 'offers') return { offers: await offersOf(service) };
    if (m.op === 'ask') {
      const to = String(m.to || '');
      if (!HEX64.test(to)) throw new Error("to: an arcade's node id");
      await svcMay(service);
      return svcAsk(to, service, m.body, m.timeout);
    }
    if (m.op === 'local') {
      const b = m.body && typeof m.body === 'object' ? m.body : {}, f = service === 'models' && Object.hasOwn(MODEL_OPS, String(b.what)) ? MODEL_OPS[b.what] : null;
      if (!f) throw new Error(`no ${service} helper on this arcade`);
      if (b.what !== 'offers') await svcMay(service);
      return { result: await f(b) };
    }
    // Ausgeben ohne Karte gibt es hier nicht: jede Zahlung zeigt ihre eigene
    if (m.op === 'allowance') return { allowance: { per_day: 0, spent_today: 0, left: 0, payments: [] } };
    if (m.op === 'ask_allowance') throw new Error('this arcade gives no allowances: each payment is asked on its own card');
    throw new Error('svc ops are offers, ask, local, allowance and ask_allowance');
  }

  async function llm(m) {
    if (m.op === 'offers') {
      const l = (await modelOffers()).map((o) => ({ ...o, models: o.offer.models.filter(isChat) })).filter((o) => o.models.length);
      return { offers: l.map((o) => ({ seller: o.arcade, here: false, name: o.name || '', tag: o.tag || '', max_out: o.offer.max_out, free: o.models.every((x) => !x.in && !x.out),
        models: o.models.map((x) => ({ id: x.id })), credit: credit[o.arcade] ?? null,
        prices: o.models.map((x) => ({ leg: 'arctest', label: 'ARCADE per million tokens', model: x.id, in: coins(x.in), out: coins(x.out) })) })) };
    }
    if (m.op === 'chat') {
      await svcMay('models', `Let ${app()} use your model credit?`, [
        `${app()} asks to send prompts to shared AI models at other arcades, paid from your ARCADE credit at the sellers (free models cost nothing).`,
        'It sees the replies; it cannot buy more credit or move your coins.']);
      return { ...(await chatAt(m.req || {})), leg: 'arctest' };
    }
    throw new Error(m.op === 'image' ? "pictures aren't shared on this arcade yet" : 'llm ops are offers, chat and image');
  }

  // ---------------------------------------------------------------- versiegelte Nachrichten (v1 msgsvc.rs node_*)
  const PER_HOUR = 30;
  async function talks(a) {
    const C = await X.crypto(), at = `arcade-node:${C.bytesToHex(C.sha256(new TextEncoder().encode(`${a.myKey()} ${X.page()}`))).slice(0, 24)}`;
    let l = [];
    try { l = a.openNote(localStorage.getItem(at) || '') || []; } catch { /* noch nichts */ }
    if (!Array.isArray(l)) l = [];
    return { l, keep: () => { try { localStorage.setItem(at, a.sealNote(l.slice(0, 500))); } catch { /* nur in diesem Fenster */ } } };
  }
  async function node(m) {
    if (!['identity', 'send', 'sent', 'replies'].includes(m.op)) throw new Error('node ops are identity, send, sent and replies');
    if (!X.account()) throw new Error('sign in first: sealed messages belong to a player who is signed in');
    if (!await X.allowed('node')) throw new Error('declined');
    const a = await X.arcade(), t = await talks(a);
    if (m.op === 'identity') return { pubkey: a.myKey(), contactcode: a.myKey(), network: 'arcade-testnet', maxbytes: a.nodeMost };
    if (m.op === 'sent') return { sent: t.l.slice(0, 50) };
    if (m.op === 'send') {
      const to = String(m.to || '').trim().toLowerCase(), text = typeof m.body === 'string' ? m.body : JSON.stringify(m.body ?? null);
      if (!HEX64.test(to)) throw new Error("to is another node's public key (64 hex)");
      if (t.l.filter((s) => s.created > now() - 3600).length >= PER_HOUR) throw new Error('thirty messages an hour per page: wait until the hour turns');
      const ids = await X.one(() => a.nodeSend(null, to, text));
      if (!ids) throw new Error('declined');
      t.l.unshift({ to, txid: ids[0], created: now() }); t.keep();
      return { txid: ids[0], to, fromaddress: a.mine().address, size: new TextEncoder().encode(text).length + 8, fee: X.pep(ids.fee), total: X.pep(ids.fee) };
    }
    // Antworten: nur von denen, denen diese Seite schrieb, und erst seit sie es tat
    const first = {};
    for (const s of t.l) first[s.to] = Math.min(first[s.to] ?? Infinity, s.created);
    const after = Number(m.after) || 0, limit = Math.max(1, Math.min(100, Math.floor(Number(m.limit) || 100)));
    return { replies: a.nodeMails().filter((e) => e.sender in first && e.t >= first[e.sender]).map((e) => {
      let json = null; try { json = JSON.parse(e.text); } catch { /* Text */ }
      return { id: e.t * 1000 + parseInt(e.id.slice(0, 3), 16), txid: e.id, block: e.h, blocktime: e.t, frompubkey: e.sender, fromaddress: e.from, body: e.text, json, read: false, protocol: 1,
        apihash: (e.stamp || '').slice(6, 14), compatible: true };
    }).filter((r) => r.id > after).sort((x, y) => x.id - y.id).slice(0, limit) };
  }

  // ---------------------------------------------------------------- Apps, Betreiber der Seite
  async function apps(m) {
    if (m.op !== 'open') throw new Error('apps ops here: open (the list is GET /r/apps)');
    const all = (await X.get('/api/apps')).apps || [], a = all.find((x) => x.id === String(m.id || ''));
    if (!a) throw new Error('no such app on this arcade');
    if (a.page && a.page === X.page()) throw new Error('that is this app');
    const title = clip(a.name || 'App', 80);
    if (!await X.one(() => X.card(`${app()} wants to open ${title}`, [`${title}${a.by ? ` by ${clip(a.by, 40)}` : ''} opens in its own window. ${app()} cannot see or control it.`], 'Allow', 'No'))) throw new Error('declined');
    const l = document.createElement('a');
    l.href = new URL(a.url || `/app/?id=${a.card}`, location.origin).href; l.target = '_blank'; l.rel = 'noopener'; l.click();
    return { opened: a.id, title };
  }
  async function owner(m) {
    if (m.op === 'identity') {
      const row = ((await X.get('/r/apps?limit=500')).apps || []).find((x) => x.txid === X.page()) || {}, me = X.sees() ? X.myAddress() : null;
      const same = (a) => !!me && !!a && a === (me[row.chain] || '');
      return { owner: same(row.creator) && same(row.owner), creator: row.creator || null, holder: row.owner || null, network: row.chain || null };
    }
    if (m.op === 'send') {
      const { arcade, seq, op, ...request } = m;
      return X.ownerSend(request);
    }
    throw new Error('owner ops are identity and send');
  }

  // ---------------------------------------------------------------- Dateien
  let saves = false;
  async function files(m) {
    if (m.op !== 'save') throw new Error('files ops are save');
    const r = await X.save(m, saves);
    saves = true;
    return r;
  }

  // ---------------------------------------------------------------- ein Ordner auf dem Geraet (v1 foldersvc.rs)
  const IO = 8 << 20, QUOTA = 200 << 20, MOST = 20000, LIST = 5000;
  let root = null, held = null, line = Promise.resolve();
  const CANT = 'this browser cannot give an app a folder: it works in Chrome, Edge and other Chromium browsers that allow it';
  function parts(p) {
    const s = String(p ?? '');
    if (s.length > 1024) throw new Error('path: at most 1024 characters');
    if (s.includes('\0')) throw new Error('path: no NUL characters');
    if (/^[/\\]/.test(s)) throw new Error('path: relative to the folder, not absolute');
    const out = s.split(/[/\\]/).filter((c) => c && c !== '.');
    if (out.includes('..')) throw new Error('path: no .. in it');
    if (out.some((c) => c.includes(':'))) throw new Error('path: no : in it');
    return out;
  }
  async function dirAt(ps) {
    let d = root;
    for (const c of ps) { try { d = await d.getDirectoryHandle(c); } catch { throw new Error('no such folder in the folder'); } }
    return d;
  }
  async function childOf(d, name) {
    try { return await d.getFileHandle(name); } catch (e) { if (e.name !== 'NotFoundError' && e.name !== 'TypeMismatchError') throw e; }
    try { return await d.getDirectoryHandle(name); } catch { return null; }
  }
  async function row(name, h) {
    if (h.kind === 'directory') return { name, kind: 'dir', dir: true, size: 0, modified: null };
    const f = await h.getFile();
    return { name, kind: 'file', dir: false, size: f.size, modified: Math.floor(f.lastModified / 1000) };
  }
  async function total() {
    let bytes = 0, n = 0;
    for (const stack = [root]; stack.length;) {
      for await (const h of stack.pop().values()) {
        if (++n > MOST) throw new Error('the folder is full: it holds more than 20,000 entries');
        if (h.kind === 'directory') stack.push(h); else bytes += (await h.getFile()).size;
      }
    }
    return bytes;
  }
  const FOLDER = {
    async list(m) {
      const ps = parts(m.path), d = await dirAt(ps), entries = [];
      let more = false;
      for await (const [name, h] of d.entries()) { if (entries.length >= LIST) { more = true; break; } entries.push(await row(name, h)); }
      entries.sort((a, b) => b.dir - a.dir || (a.name < b.name ? -1 : 1));
      return { path: ps.join('/'), entries, more };
    },
    async stat(m) {
      const ps = parts(m.path), path = ps.join('/');
      if (!ps.length) return { ...(await row(root.name, root)), exists: true, path };
      let h = null;
      try { h = await childOf(await dirAt(ps.slice(0, -1)), ps.at(-1)); } catch { /* gibt es nicht */ }
      return h ? { ...(await row(ps.at(-1), h)), exists: true, path } : { exists: false, path };
    },
    async read(m) {
      const ps = parts(m.path), h = ps.length ? await childOf(await dirAt(ps.slice(0, -1)), ps.at(-1)) : root;
      if (!h) throw new Error('no such file in the folder');
      if (h.kind !== 'file') throw new Error('not a file');
      const f = await h.getFile(), as = m.as === 'base64' ? 'base64' : 'text';
      if (f.size > IO) throw new Error('too big: a read is at most 8 MB');
      const b = await f.arrayBuffer();
      let data;
      if (as === 'base64') data = X.b64(b);
      else try { data = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(b); } catch { throw new Error('not text: read it with as: base64'); }
      return { path: ps.join('/'), size: f.size, as, data };
    },
    async write(m) {
      const ps = parts(m.path);
      if (!ps.length) throw new Error('path: name a file');
      let bytes;
      if (m.as === 'base64') { try { bytes = new Uint8Array(X.unb64(String(m.data))); } catch { throw new Error('data: not base64'); } } else bytes = new TextEncoder().encode(String(m.data ?? ''));
      if (bytes.length > IO) throw new Error('too big: a write is at most 8 MB');
      const d = await dirAt(ps.slice(0, -1)), was = await childOf(d, ps.at(-1));
      if (was && was.kind === 'directory') throw new Error('that is a folder');
      const old = was ? (await was.getFile()).size : 0;
      if (!held || Date.now() - held.at > 60000) held = { at: Date.now(), bytes: await total() };
      if (held.bytes - old + bytes.length > QUOTA) throw new Error('the folder is full: an app may keep at most 200 MB in it');
      const w = await (await d.getFileHandle(ps.at(-1), { create: true })).createWritable();
      await w.write(bytes); await w.close();
      held.bytes += bytes.length - old;
      return { path: ps.join('/'), size: bytes.length };
    },
    async mkdir(m) {
      const ps = parts(m.path);
      if (!ps.length) throw new Error('path: name a folder');
      let d = root, made = false;
      for (const c of ps) {
        const h = await childOf(d, c);
        if (h && h.kind === 'file') throw new Error('a file is in the way');
        if (!h) made = true;
        d = h || await d.getDirectoryHandle(c, { create: true });
      }
      return { path: ps.join('/'), made };
    },
    async remove(m) {
      const ps = parts(m.path);
      if (!ps.length) throw new Error("path: the folder itself can't be removed");
      const d = await dirAt(ps.slice(0, -1)), h = await childOf(d, ps.at(-1));
      if (!h) throw new Error('no such file in the folder');
      try { await d.removeEntry(ps.at(-1)); } catch (e) { throw new Error(h.kind === 'directory' ? 'a folder is removed only when it is empty' : `can't remove it: ${e.message}`); }
      held = null;
      return { path: ps.join('/'), removed: true };
    },
  };
  async function folder(m) {
    if (m.op === 'granted') return { granted: !!root, name: root ? root.name : null };
    if (m.op === 'ask') {
      if (typeof window.showDirectoryPicker !== 'function') throw new Error(CANT);
      const why = clip(m.why, 200).trim();
      let bad = null;
      // der Dialog des Browsers darf nur direkt aus dem Klick heraus aufgehen
      const got = await X.one(() => X.card(`${app()} asks for a folder to work in`, [...(why ? [`The app says: ${why}`] : []),
        'Pick one folder on this device. The app may read, write and remove files in it, and nowhere else, until you close this window. Best is a new, empty folder.'], 'Choose folder', 'No',
      () => window.showDirectoryPicker({ mode: 'readwrite' }).catch((e) => { bad = e; return null; })));
      if (!got) throw new Error(bad && bad.name !== 'AbortError' ? `the browser gave no folder: ${bad.message}` : 'Cancelled.');
      root = got; held = null;
      return { granted: true, name: root.name };
    }
    if (!Object.hasOwn(FOLDER, String(m.op))) throw new Error('folder ops are granted, ask, list, stat, read, write, mkdir and remove');
    if (!root) throw new Error('no folder: ask for one first (arcade.folder.ask)');
    // eines nach dem anderen, damit zwei Schreibzugriffe nicht zusammen ueber die Grenze gehen
    const r = line.then(() => FOLDER[m.op](m));
    line = r.catch(() => {});
    return { value: await r };
  }

  // ---------------------------------------------------------------- Farben (die beiden Kleider der Arcade-Seite, style.css)
  const LOOKS = {
    atlantis: { bg: '#020c15', panel: '#06202f', 'panel-2': '#0a2f43', ink: '#e2f8ff', muted: '#a3c4d0', line: '#17495e', faint: '#6f97a6', accent: '#7fe6ff', 'accent-ink': '#02141f', 'accent-soft': '#0d3a4e', 'warn-bg': '#33210f', 'warn-line': '#ffb35c', bad: '#ff7d4f' },
    oasis: { bg: '#04010b', panel: '#12042a', 'panel-2': '#1f0a40', ink: '#effcff', muted: '#b9b0d6', line: '#3a1c6b', faint: '#8a7fb0', accent: '#00f0ff', 'accent-ink': '#04010b', 'accent-soft': '#10284a', 'warn-bg': '#2b2708', 'warn-line': '#ffe600', bad: '#ff2bd6' },
  };
  function look() {
    let name = 'atlantis';
    try { if (localStorage.getItem('scifi-theme') === 'oasis') name = 'oasis'; } catch { /* Standard */ }
    return { name, layout: 'window', scheme: 'dark', font: 'system-ui, sans-serif', size: 14, radius: 10, light: LOOKS[name], dark: LOOKS[name] };
  }
  window.addEventListener('storage', (e) => { if (e.key === 'scifi-theme' || e.key === null) X.send({ arcade: 'theme', event: true, theme: look() }); });
  async function theme(m) {
    if (m.op !== 'get') throw new Error('theme ops here: get');
    return { theme: look() };
  }

  return { svc, llm, node, apps, owner, files, folder, theme };
}
