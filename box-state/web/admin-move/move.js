// Umzug des Admin-Tresors auf den eigenen Port (A-W04, 2026-12-21; nur fuer die Uebergangszeit, kein Admin-Code).
// Oeffnet http://<gleicher Name>:81/admin/#move, gibt dorthin den verschluesselten Tresor und loescht ihn hier erst,
// wenn die neue Seite genau denselben Block zurueckmeldet. Antworten nur von genau dieser Herkunft.
(() => {
  const VAULT = 'monos-admin-vault';
  const NEW = `http://${location.hostname}:81`;
  const $ = (s) => document.getElementById(s);
  const msg = (t) => { $('msg').textContent = t; };
  $('new').textContent = `${NEW}/admin/`;
  const raw = localStorage.getItem(VAULT);
  if (raw === null) {
    $('has').textContent = 'In diesem Browser liegt kein Tresor (mehr). Öffne den Admin unter der neuen Adresse.';
    $('go').disabled = true;
    return;
  }
  let w = null;
  addEventListener('message', (e) => {
    if (e.origin !== NEW || !w || e.source !== w || !e.data) return;
    if (e.data.a === 'ready') w.postMessage({ a: 'vault', v: raw }, NEW);
    else if (e.data.a === 'stored') {
      if (e.data.v === raw) {
        localStorage.removeItem(VAULT);
        $('go').disabled = true;
        msg('Fertig: Der Tresor liegt jetzt unter der neuen Adresse und ist hier gelöscht. Setz dir ein Lesezeichen auf die neue Adresse.');
      } else msg('Die neue Seite meldet einen anderen Block zurück – hier wurde nichts gelöscht.');
    } else if (e.data.a === 'refused') msg(`Nicht übernommen: ${e.data.why}. Hier wurde nichts gelöscht.`);
  });
  $('go').addEventListener('click', () => {
    w = window.open(`${NEW}/admin/#move`, 'monos-admin');
    if (!w) msg('Das neue Fenster wurde blockiert – bitte Pop-ups für diese Seite erlauben und noch einmal klicken.');
    else msg('Neues Fenster offen, warte auf die neue Seite ...');
  });
})();
