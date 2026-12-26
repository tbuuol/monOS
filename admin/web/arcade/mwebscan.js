// MWEB-Scan im Web-Worker (mweb.js verteilt die Ausgaenge auf mehrere davon): bekommt den Scan-Key und die eigenen
// Spend-Pubkeys der Unteradressen, prueft Datensatz fuer Datensatz (mwebcore.js scan) und meldet nur die eigenen zurueck.
import * as M from './mwebcore.js?v=3';

let a = 0n;
let subs = new Map();

self.onmessage = (ev) => {
  const m = ev.data;
  if (m.init) {
    a = BigInt(`0x${m.a}`);
    subs = new Map(m.subs);
    self.postMessage({ ready: true });
    return;
  }
  const recs = new Uint8Array(m.recs);
  const found = [];
  const n = recs.length / 157;
  for (let i = 0; i < n; i++) {
    const f = M.scan(recs.subarray(i * 157, i * 157 + 157), a, subs);
    if (f) found.push({ id: f.id, value: f.value.toString(), index: f.index, height: m.heights[i], commit: f.commit, ke: f.ke, ko: f.ko });
  }
  self.postMessage({ job: m.job, n, found });
};
