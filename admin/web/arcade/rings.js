// Anklingeln (rings.rs, wie arcade-v1 rings.js): jemand aus dem Adressbuch klingelt aus einer App, bei der hier
// "Ringing" eingeschaltet ist. Solange dieser Tab offen und entsperrt ist, fragt er die Box, was klingelt - damit haelt
// sie den Klingel-Raum. Adressbuch und Schalter kennt nur dieser Browser: was nicht passt, verschwindet hier still.
let X = null, on = false, run = 0, after = 0;
const shown = new Map(), closed = new Set();
let bc = null;
try { bc = new BroadcastChannel('arcade-rings'); bc.onmessage = (e) => { if (e.data?.done) done(String(e.data.done), true); }; } catch { /* ein Tab */ }

/** o: {api, apps(), apply(card) -> bool, known(address), esc, opened(app)}; */
export function setup(o) { X = o; }
/** An oder aus, je nachdem ob das Konto offen ist und eine App klingeln darf */
export function set(want) {
  if (want === on) return;
  on = want;
  if (on) listen(++run); else { run++; for (const id of [...shown.keys()]) drop(id); }
}
const pause = (ms) => new Promise((ok) => setTimeout(ok, ms));
async function listen(me) {
  while (run === me) {
    let r;
    try { r = await X.get(`/rt/rings?after=${after}&wait=25`); } catch { await pause(8000); continue; }
    if (run !== me) return;
    for (const x of r.rings || []) { after = Math.max(after, x.n | 0); await ring(x).catch(() => {}); }
  }
}
async function ring(r) {
  if (closed.has(r.id) || shown.has(r.id)) return;
  const app = (await X.apps()).find((a) => a.card && a.page === r.page);
  if (!app || !X.allowed(app.card)) return;
  const c = await X.known(r.from, r.tag);
  if (!c || !on) return;
  const who = r.tag ? `@${r.tag}` : c.name;
  const el = document.createElement('div');
  el.className = 'toast ring'; el.setAttribute('role', 'alertdialog'); el.setAttribute('aria-label', `${who} is ringing you`);
  el.innerHTML = `<div class="rgt"><b>${X.esc(who)}</b> is ringing you in <b>${X.esc(app.name)}</b>${r.line ? `<p>${X.esc(r.line)}</p>` : ''}
    <div class="row tight"><a class="btn" href="${X.esc(app.url || `/app/?id=${app.card}`)}&ring=${encodeURIComponent(r.id)}" target="_blank" rel="noopener">Open</a><button type="button" class="alt">Not now</button></div></div>`;
  el.querySelector('a').onclick = () => { X.opened(app); setTimeout(() => done(r.id), 0); };
  el.querySelector('button').onclick = () => done(r.id);
  X.box().appendChild(el);
  shown.set(r.id, el);
  setTimeout(() => done(r.id, true), 45000);
  try {
    if (document.hidden && Notification.permission === 'granted') {
      const n = new Notification(`${who} is ringing you`, { body: `${app.name}${r.line ? `: ${r.line}` : ''}`, tag: `ring-${r.id}` });
      n.onclick = () => { window.focus(); n.close(); };
    }
  } catch { /* dieses Geraet zeigt keine */ }
}
function drop(id) { shown.get(id)?.remove(); shown.delete(id); }
function done(id, quiet) { closed.add(id); drop(id); if (!quiet) bc?.postMessage({ done: id }); }
