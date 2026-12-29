// Private Gruppen wie arcade-v1 (arcaded grpsvc.rs). Reine Logik ohne Seite: arc.js und das App-Fenster nutzen dieselbe.
//   Gruppe     = ein eigenes Schluesselpaar; Kennung = sha256(oeffentlich)[:8]; root = ihre erste Kennung
//   Einladung  = private Nachricht an jedes Mitglied (und an uns selbst): INVITE + JSON mit dem Gruppenschluessel
//   Zeile      = private Nachricht an den Gruppenschluessel; von wem sie ist, sagt die Adresse, die sie bezahlt hat
//   Austritt   = Zeile LEFT, gilt nur von der eigenen Adresse; Aenderung = Zeile UPDATE von einem Admin
//   Entfernen  = neuer Schluessel mit rotated_from, nur an die uebrigen Mitglieder
// Nichts davon wird gespeichert: der Stand entsteht bei jedem Laden neu aus den Nachrichten auf der Chain.
import * as M from './arcmsg.js?v=4';

export const INVITE = '\u0000arcade-group/1\n', LEFT = '\u0000arcade-group-left/1\n', UPDATE = '\u0000arcade-group-v1/1\n';
export const MOST = 50;
const HEX64 = /^[0-9a-f]{64}$/, ID = /^[0-9a-f]{16}$/, ADDR = /^[1-9A-HJ-NP-Za-km-z]{25,64}$/;
const now = () => Math.floor(Date.now() / 1000);
/** So lange (s) bleibt stehen, was nicht mehr im Mempool wartet: bis dahin steht es in einem Block, oder es kam nie */
export const HOLD_GONE = 60;
const member = (m) => (m && HEX64.test(m.key) && ADDR.test(m.address) ? { tag: /^[a-z0-9_]{1,24}$/i.test(m.tag || '') ? m.tag : null, key: m.key, address: m.address } : null);
const extras = (v) => ({
  admins: (Array.isArray(v?.admins) ? v.admins : []).filter((k) => HEX64.test(k)).slice(0, 200),
  description: typeof v?.description === 'string' ? v.description.slice(0, 1000) : '',
  picture: /^data:image\/(png|jpeg|webp|gif);base64,[A-Za-z0-9+/=]{1,12000}$/.test(v?.picture || '') ? v.picture : null,
  pinned: HEX64.test(v?.pinned || '') ? v.pinned : null,
});
/** Eine Einladung lesen: nur wenn Schluessel und Kennung zusammenpassen */
function invited(text) {
  try {
    const g = JSON.parse(text.slice(INVITE.length));
    if (!HEX64.test(g.secret) || !HEX64.test(g.public)) return null;
    const key = M.groupKey(g.secret), id = M.groupId(g.public);
    if (key.pubkey !== g.public || g.id !== id) return null;
    return { id, root: ID.test(g.root || '') ? g.root : id, name: String(g.name || 'Group').replace(/[\u0000-\u001f]/g, ' ').slice(0, 60), key,
      members: (Array.isArray(g.members) ? g.members : []).slice(0, 500).map(member).filter(Boolean), creator: HEX64.test(g.creator || '') ? g.creator : '',
      rotated: ID.test(g.rotated_from || '') ? g.rotated_from : null, created: Number(g.created) || 0, v1: extras(g.v1), left: new Set(), mineLeft: false, next: null };
  } catch { return null; }
}
export const isAdmin = (g, key) => g.creator === key || g.v1.admins.includes(key);

/** Alle Nachrichten eines Kontos: me = {secret, pubkey}, address = seine ARCADE-Adresse */
export function book(me, address) {
  const raw = [], seen = new Set(), opened = new Map(), local = new Map(), readers = new Map(), direct = M.reader(me);
  let groups = new Map(), mails = [], lines = [];
  const pool = new Map();   // txid -> was im Mempool wartet: {it, tried (Schluessel), e (geoeffnet) oder null, last}
  let came = 0;
  const waits = () => [...pool.values()].map((w) => w.e).filter((e) => e && !opened.has(e.id));
  const entry = (it, x, gid) => ({ ...M.parseBody(x.message), id: x.first, sender: x.sender, from: it.from, h: it.h, t: it.t || 0, gid, n: it.n, stamp: x.stamp });

  function newest(g) { let x = g; for (let i = 0; x.next && groups.has(x.next) && i < 1000; i++) x = groups.get(x.next); return x; }
  /** Wer uns einlud (Paket 7): Schluessel und Adresse, wann. Was in der Gruppe davor geschrieben wurde, ist fuer uns nicht neu */
  const by = (e) => ({ id: e.id, key: e.sender, from: e.from, h: e.h, t: e.t });
  function invite(e) {
    const g = invited(e.text);
    if (!g) return false;
    const old = groups.get(g.id);
    if (old) {   // wer ausgetreten ist, kann wieder eingeladen werden
      if (old.mineLeft) { old.mineLeft = false; old.members = g.members; old.left.delete(address); old.by = by(e); }
      return true;
    }
    const prev = g.rotated && groups.get(g.rotated);
    if (prev) {
      if (!isAdmin(prev, e.sender) || prev.next) return true;   // nur ein Admin vergibt einen neuen Schluessel
      prev.next = g.id; g.root = prev.root; g.mineLeft = prev.mineLeft; g.by = prev.by;
    }
    g.by ||= by(e);
    groups.set(g.id, g);
    return true;
  }
  function line(e) {
    const g = groups.get(e.gid), top = newest(g), has = (x) => x.members.some((m) => m.address === e.from);
    if (!has(g) || !has(top)) return;   // kein Mitglied (mehr)
    let kind = 'line';
    if (e.added) {
      for (const m of e.added.map(member).filter(Boolean)) {
        if (!top.members.some((x) => x.key === m.key)) top.members.push(m);
        top.left.delete(m.address);
      }
      kind = 'added';
    } else if (e.text.startsWith(LEFT)) {
      top.left.add(e.from);
      if (e.from === address) top.mineLeft = true;
      kind = 'left';
    } else if (e.text.startsWith(UPDATE)) {
      if (!isAdmin(g, e.sender)) return;
      try { const v = JSON.parse(e.text.slice(UPDATE.length)), all = extras(v); for (const k of ['admins', 'description', 'picture', 'pinned']) if (v[k] != null) top.v1[k] = all[k]; } catch { return; }
      kind = 'update';
    }
    lines.push({ ...e, kind, root: top.root });
  }
  /** Alles in der Reihenfolge der Chain noch einmal durchgehen */
  function replay() {
    groups = new Map(); mails = []; lines = [];
    const early = new Map();   // Zeilen aus der Zeit vor unserer Einladung
    const wait = waits(), had = new Set(wait.map((e) => e.id));
    const all = [...opened.values(), ...wait, ...[...local.values()].filter((e) => !opened.has(e.id) && !had.has(e.id))].sort((a, b) => a.h - b.h || a.n - b.n);
    for (const e of all) {
      if (e.gid) { if (groups.has(e.gid)) line(e); else early.set(e.gid, [...(early.get(e.gid) || []), e]); continue; }
      if (e.stamp != null || !e.text.startsWith(INVITE)) { mails.push(e); continue; }
      if (!invite(e)) continue;
      for (const [gid, list] of early) if (groups.has(gid)) { early.delete(gid); list.forEach(line); }
    }
  }
  /** Zeilen mit allen Gruppenschluesseln suchen, auch in schon gelesenen Nachrichten */
  function openLines() {
    let n = 0;
    for (const g of groups.values()) {
      const r = readers.get(g.id) || { at: 0, read: M.reader(g.key) };
      readers.set(g.id, r);
      for (; r.at < raw.length; r.at++) {
        const it = raw[r.at], x = r.read.add(it.txid, it.from, it.p);
        if (x && !opened.has(x.first)) { opened.set(x.first, entry(it, x, g.id)); n++; }
      }
    }
    return n;
  }
  /** Wartendes mit unserem und den Gruppenschluesseln probieren, jeden Schluessel nur einmal */
  function openPool() {
    let n = 0;
    for (const w of pool.values()) {
      if (w.e || seen.has(w.it.txid)) continue;
      for (const [gid, key] of [[null, me], ...[...groups.values()].map((g) => [g.id, g.key])]) {
        if (w.tried.has(gid)) continue;
        w.tried.add(gid);
        const x = M.reader(key).add(w.it.txid, w.it.from, w.it.p);
        if (x) { w.e = entry(w.it, x, gid); n++; break; }
      }
    }
    return n;
  }
  const find = (id) => { const g = [...groups.values()].find((x) => x.id === id || x.root === id); return g ? newest(g) : null; };
  const file = (g) => ({ id: g.id, root: g.root, name: g.name, secret: M.secretHex(g.key), public: g.key.pubkey, members: g.members, creator: g.creator,
    rotated_from: g.rotated, created: g.created, invited: now(), v1: g.v1 });
  const inviteTo = (g, keys) => { const m = M.plain(INVITE + JSON.stringify(file(g))); return keys.map((k) => M.sealTo(me, k, m)); };
  // die eigene Fassung zuerst: bricht das Senden ab, wissen wir von der Gruppe
  const everyone = (g) => [me.pubkey, ...g.members.filter((m) => m.key !== me.pubkey && !g.left.has(m.address)).map((m) => m.key)];
  const say = (g, body) => M.sealTo(me, g.key.pubkey, body);

  return {
    /** Nachrichten von der Box; -> die Eintraege, die neu dazukamen */
    add(items) {
      const before = new Set(opened.keys());
      for (const it of items) {
        if (seen.has(it.txid)) continue;
        seen.add(it.txid);
        const x = { ...it, n: raw.length };
        raw.push(x);
        const got = direct.add(x.txid, x.from, x.p);
        if (got) opened.set(got.first, entry(x, got, null));
      }
      for (const id of pool.keys()) if (seen.has(id)) pool.delete(id);   // steht jetzt in einem Block
      if (raw.length) { replay(); if (openLines()) replay(); if (openPool()) replay(); }
      return [...mails, ...lines].filter((e) => !before.has(e.id) && opened.has(e.id));
    },
    /** Was im Mempool wartet, jedes Mal die ganze Liste (wie v1 nur Nachrichten aus einer Transaktion).
     *  -> {fresh: Eintraege, die neu dazukamen, gone: etwas von uns wartet dort nicht mehr (steht es im Block?)} */
    waiting(items) {
      const t = now(), before = new Set(waits().map((e) => e.id)), there = new Set();
      let changed = false, gone = false;
      for (const it of items) {
        there.add(it.txid);
        if (seen.has(it.txid)) continue;
        const w = pool.get(it.txid);
        if (w) w.last = t; else pool.set(it.txid, { it: { ...it, h: Infinity, t, n: 1e9 + came++ }, tried: new Set(), e: null, last: t });
      }
      for (const [id, w] of pool) {
        if (there.has(id)) continue;
        if (w.e && t - w.last < HOLD_GONE) { gone = true; continue; }
        pool.delete(id);
        changed ||= !!w.e;
      }
      if (openPool()) { replay(); openLines(); openPool(); changed = true; }   // eine wartende Einladung bringt einen Schluessel mit
      if (changed) replay();
      const now_ = new Set(waits().map((e) => e.id));
      return { fresh: [...mails, ...lines].filter((e) => now_.has(e.id) && !before.has(e.id)), gone, changed };
    },
    /** Eben Gesendetes, bis es in einem Block steht. gid: an diese Gruppe; sonst eine Einladung an uns selbst */
    sent(id, text, gid, more) {
      if (!id || opened.has(id)) return;
      local.set(id, { text, id, sender: me.pubkey, from: address, h: Infinity, t: 0, gid: gid || null, n: raw.length + local.size, ...more });
      replay();
    },
    mails: () => mails,
    lines: (root) => lines.filter((l) => l.root === root),
    groups: () => [...groups.values()].filter((g) => !g.next && !g.mineLeft),
    find,
    /** Jede Aufgabe -> {g, payloads (hex), need, note(ids)}: sind `need` Eintraege draussen, traegt note das Gesendete hier ein */
    create(name, members, description, tag) {
      const n = name.trim();
      if (!n || [...n].length > 60 || new TextEncoder().encode(n).length > 60) throw new Error('A group name has 1 to 60 characters.');
      const key = M.groupKey(), id = M.groupId(key.pubkey), list = [...members.filter((m) => m.key !== me.pubkey), { tag: tag || null, key: me.pubkey, address }].map((m) => ({ ...member(m), tag: m.tag || null }));
      const g = { id, root: id, name: n, key, members: list, creator: me.pubkey, rotated: null, created: now(), v1: { admins: [me.pubkey], description: (description || '').trim(), picture: null, pinned: null }, left: new Set() };
      return this.keyed(g);
    },
    keyed(g) {
      const text = INVITE + JSON.stringify(file(g)), parts = inviteTo(g, everyone(g));
      return { g, payloads: parts.flat(), need: parts[0].length, note: (ids) => this.sent(ids[0], text) };
    },
    say(g, text) { const payloads = say(g, M.plain(text)); return { g, payloads, need: payloads.length, note: (ids) => this.sent(ids[0], text, g.id) }; },
    leave(g) { return this.say(g, LEFT + JSON.stringify({ at: now() })); },
    update(g, v) { if (!isAdmin(g, me.pubkey)) throw new Error('Only the admins of this group can change it.'); return this.say(g, UPDATE + JSON.stringify(v)); },
    invite(g, members, words) {
      const fresh = members.filter((m) => !g.members.some((x) => x.key === m.key && !g.left.has(x.address)));
      if (!fresh.length) throw new Error('Everybody named is already in this group.');
      if (fresh.length > MOST) throw new Error(`At most ${MOST} people at a time.`);
      const added = fresh.map((m) => member(m)), text = words(added);
      const next = { ...g, members: [...g.members.filter((m) => !added.some((a) => a.key === m.key)), ...added] };
      const first = inviteTo(next, added.map((m) => m.key)).flat();
      const payloads = [...first, ...say(g, M.structured({ text, v1_added: added }))];
      return { g, payloads, need: payloads.length, note: (ids) => this.sent(ids[first.length], text, g.id, { added }) };
    },
    remove(g, keys) {
      if (!isAdmin(g, me.pubkey)) throw new Error('Only the admins of this group can remove members.');
      if (keys.includes(me.pubkey)) throw new Error('To go yourself, leave the group.');
      if (!g.members.some((m) => keys.includes(m.key))) throw new Error('Nobody named is in this group.');
      const key = M.groupKey();
      const n = { ...g, id: M.groupId(key.pubkey), key, rotated: g.id, members: g.members.filter((m) => !keys.includes(m.key) && !g.left.has(m.address)),
        v1: { ...g.v1, admins: g.v1.admins.filter((k) => !keys.includes(k)) }, left: new Set() };
      return this.keyed(n);
    },
  };
}
