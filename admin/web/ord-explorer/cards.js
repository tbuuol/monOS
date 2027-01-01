// Eigene Sammelkarten (Karten-Packs, Nutzer 2026-12-31): der Explorer zeichnet sie selbst, mit derselben Kopie des Haupt-Scripts wie
// das Wallet (/cards-engine.js, Byte fuer Byte wie eingeschrieben). Fremdes HTML laeuft dafuer nie: was eine Karte ist, sagt der eigene
// Dienst (ordexplorer packs.rs: vom Haupt-Script abstammend und genau der freigegebene Inhalt). Alles andere bleibt "HTML" mit Klick.
let engine = null;
const load = () => engine ??= new Promise((ok, no) => {
  const s = document.createElement('script');
  s.src = '/cards-engine.js?v=1';
  s.onload = () => (globalThis.AvatarEngine ? ok(globalThis.AvatarEngine) : no(new Error('cards')));
  s.onerror = () => { engine = null; s.remove(); no(new Error('cards')); };
  document.head.append(s);
});
const all = new Map();   // Kette -> {tip, by: Id -> Karte, run}
/** Was gerade bekannt ist (sofort), oder null */
export const known = (net) => all.get(net)?.by || null;
/** Alle Karten einer Kette zum Stand `tip`: Map Id -> {number, a, E}. `get`: die Frage an den Dienst */
export async function cards(net, tip, get) {
  const c = all.get(net) || {};
  all.set(net, c);
  if (c.by && c.tip >= tip) return c.by;
  return c.run ??= (async () => {
    const v = await get('packs'), by = new Map();
    if (v.parent) {
      const E = await load(), other = new Set(v.other), l = v.txs.flatMap(([tx, h, n]) => n.map((i) => ({ id: `${tx}i${i}`, hash: v.hashes[h] })));
      E.assign(l).forEach((a, i) => { if (a.valid && !other.has(l[i].id)) by.set(l[i].id, { number: a.number, a, E }); });
    }
    c.by = by; c.tip = v.tip;
    return by;
  })().finally(() => { c.run = null; });
}
export const name = (x) => x.E.nameOf(x.a), rarity = (x) => x.E.TIERS[x.a.tier][0], pack = (x) => Math.ceil(x.number / 5);
export const traits = (x) => Object.entries(x.E.traits(x.a));

const drawn = new Map();   // Id + Aussehen -> fertiges Bild; die letzten 200
/** Klein, ruhig, erst wenn es ins Bild kommt */
const eye = new IntersectionObserver((list) => list.forEach((e) => { if (e.isIntersecting) { eye.unobserve(e.target); e.target.show?.(); } }), { rootMargin: '300px' });
export function small(el, id, x) {
  const k = `${id} ${x.a.look}`, put = () => {
    let c = drawn.get(k);
    if (!c) {
      c = document.createElement('canvas');
      x.E.render(c, x.a, x.number, 360);
      c.setAttribute('role', 'img'); c.setAttribute('aria-label', name(x));
      drawn.set(k, c);
      if (drawn.size > 200) drawn.delete(drawn.keys().next().value);
    }
    el.replaceChildren(c);
  };
  if (drawn.has(k)) put(); else { el.replaceChildren(); el.show = put; eye.observe(el); }
}
export function big(el, x) {
  const d = document.createElement('div');
  d.className = 'tcg';
  el.replaceChildren(d);
  x.E.mount(d, x.a, x.number, 800);
}
