// "← Arcade" im App-Fenster und in den Explorern (Website-Plan 2026-12-26, A2): ist in diesem Browser noch ein Arcade-Tab
// angemeldet, schliesst sich dieses Fenster einfach, und man ist wieder dort. Ist keiner da, oder darf es sich nicht selbst
// schliessen (der Browser erlaubt das nur ohne eigenen Verlauf), fuehrt der Link wie jeder andere zur Arcade.
const arcadeOpen = () => new Promise((done) => {
  try {
    const bc = new BroadcastChannel('arcade-seal'), id = Math.random().toString(36).slice(2);
    const end = (v) => { clearTimeout(t); bc.close(); done(v); }, t = setTimeout(() => end(false), 400);
    bc.onmessage = (e) => { if (e.data?.a === 'here' && e.data.id === id) end(true); };   // antwortet app.js others
    bc.postMessage({ q: 'here', id });
  } catch { done(false); }
});
export function back(link) {
  link.addEventListener('click', async (e) => {
    if (e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    if (await arcadeOpen()) {
      window.close();
      await new Promise((ok) => { setTimeout(ok, 300); });
    }
    location.href = link.href;
  });
}
