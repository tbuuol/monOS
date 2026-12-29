// Service Worker der Arcade: nur Benachrichtigungen fuer Atomic Swaps (swap.js, admin/src/swaps.rs).
// Ein Push zeigt eine Meldung (ohne Betraege, Adressen oder Namen) und quittiert der Box die Zustellung: so weiss sie,
// dass der Browser erreichbar ist (Probe vor dem Annehmen, Lebenszeichen fuer den Markt). Kein Cache, keine Schluessel.
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));

/** Unixzeit -> "16:02", an einem anderen Tag "Dec 30, 16:02". Die Uhr ist die des Geraets, darum steht sie nicht schon im Text der Box */
function clock(t) {
  const d = new Date(t * 1000), two = (n) => String(n).padStart(2, '0'), at = `${two(d.getHours())}:${two(d.getMinutes())}`;
  return d.toDateString() === new Date().toDateString() ? at : `${d.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })}, ${at}`;
}
self.addEventListener('push', (e) => {
  let d = {};
  try { d = e.data ? e.data.json() : {}; } catch { d = {}; }
  const ack = d.id ? fetch('/api/push/ack', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ id: String(d.id) }) }).catch(() => {}) : Promise.resolve();
  const show = self.registration.showNotification(String(d.title || 'Arcade'), {
    body: [String(d.body || ''), d.until > Date.now() / 1000 ? `You have until ${clock(d.until)}.` : ''].filter(Boolean).join(' '),
    tag: d.offer ? `swap-${d.offer}` : 'arcade',
    renotify: d.t !== 'probe',
    silent: d.t === 'probe',
    data: { url: /^\/(?!\/)/.test(String(d.url || '')) ? d.url : '/#wallet' },
  });
  e.waitUntil(Promise.all([ack, show]));
});

// Ein Klick oeffnet genau diesen Swap (E4). Genommen wird nur ein Tab der Arcade selbst (Pfad "/"), nie ein laufendes Spiel (/app/ …) oder ein
// Explorer, und er wird nicht neu geladen: er bekommt nur gesagt, wohin (app.js followLink). Gibt es keinen, kommt ein neuer Tab
self.addEventListener('notificationclick', (e) => {
  e.notification.close();
  let url = new URL(e.notification.data?.url || '/#wallet', self.location.origin);
  if (url.origin !== self.location.origin) url = new URL('/#wallet', self.location.origin);   // nur zur eigenen Seite (K18)
  e.waitUntil((async () => {
    const all = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
    const tab = all.find((c) => { const u = new URL(c.url); return u.origin === self.location.origin && u.pathname === '/'; });
    if (!tab) return self.clients.openWindow(url.href);
    tab.postMessage({ arcade: 'open', hash: url.hash });
    return tab.focus().catch(() => {});
  })());
});
