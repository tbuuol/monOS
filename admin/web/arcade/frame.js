// Ein Rahmen fuer alles – uebernommen aus dem Monitor ("ENTWURF 1", /state/web/monitor/index.html, 2026-12-11), 2026-12-16
// fuer die Arcade-Seite: Formen aus den echten Positionen der Tafeln; dieselben Vielecke schneiden die Tafeln zu (clip-path)
// und werden als Linien darueber gezeichnet (Schraegen hell). Fugen 4 px. Kopf mit Schultern ueber der Mitte und Zacken in
// die Kappen der Seiten, Seiten mit grosser Schraege innen unten, Mitte (Kammer) mit Kanten parallel dazu, Fuss mit Zacken.
// Ansicht "apps": zwei Spalten (Mitte | rechts Details ueber Zuletzt) wie Stufe C des Monitors. Handy (auch quer, bis 500 px Hoehe)/Hochformat: aus.
(() => {
  const mq = matchMedia('(min-width:701px) and (orientation:landscape) and (min-height:501px)');   // dieselbe Bedingung wie in style.css
  const app = document.querySelector('.app'), NS = 'http://www.w3.org/2000/svg';
  const under = document.createElementNS(NS, 'svg'), over = document.createElementNS(NS, 'svg');
  under.setAttribute('class', 'frame-under'); over.setAttribute('class', 'frame-over');
  under.setAttribute('aria-hidden', 'true'); over.setAttribute('aria-hidden', 'true');
  app.prepend(under); app.append(over);
  const q = (s) => app.querySelector(s);
  const E0 = { top: q('.top'), left: q('#pl'), core: q('#pm'), right: q('#pr'), foot: q('.foot') };
  function box(e) { let x = 0, y = 0, n = e; while (n && n !== app) { x += n.offsetLeft; y += n.offsetTop; n = n.offsetParent; } return { x0: x, y0: y, x1: x + e.offsetWidth, y1: y + e.offsetHeight }; }
  const G = 4, TI0 = 3;
  let k = 1, s = 12, c = 14, W = 30, S = 78;
  function scale() { k = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 || 1; s = 12 * k; c = 14 * k; W = 30 * k; S = 78 * k; }
  function offLine(a, b, d, side) {
    let nx = b[1] - a[1], ny = a[0] - b[0]; const l = Math.hypot(nx, ny); nx /= l; ny /= l;
    if (nx * (side[0] - a[0]) + ny * (side[1] - a[1]) < 0) { nx = -nx; ny = -ny; }
    const kk = nx * a[0] + ny * a[1] + d;
    return { atX: (X) => [X, (kk - nx * X) / ny], atY: (Y) => [(kk - ny * Y) / nx, Y] };
  }
  const clip = (e, pts) => { const B = box(e); e.style.clipPath = 'polygon(' + pts.map(([x, y]) => `${(x - B.x0).toFixed(1)}px ${(y - B.y0).toFixed(1)}px`).join(',') + ')'; };
  const pathD = (pts) => 'M' + pts.map((p) => p[0].toFixed(1) + ',' + p[1].toFixed(1)).join('L') + 'Z';
  function off() {
    document.documentElement.classList.remove('fr');
    for (const e of [...Object.values(E0), q('.foot .live')]) if (e) e.style.clipPath = '';
    app.querySelectorAll('.ctile').forEach((e) => { e.style.cssText = ''; });
    under.innerHTML = over.innerHTML = '';
  }
  function draw() {
    if (!mq.matches) return off();
    document.documentElement.classList.add('fr');
    scale();
    if (document.body.dataset.view === 'apps') return drawTwo();
    const T = box(E0.top), HX = 16 * k, L = box(E0.left), R = box(E0.right), F = box(E0.foot), K = box(E0.core);
    const cx0 = K.x0, cx1 = K.x1, P = {};
    const hb = T.y1 - HX;
    const le = offLine([L.x0, L.y0 + c], [L.x0 + c, L.y0], G, [L.x0 - 50, L.y0 - 50]);
    const re = offLine([R.x1, R.y0 + c], [R.x1 - c, R.y0], G, [R.x1 + 50, R.y0 - 50]);
    P.top = [[T.x0, T.y0], [T.x1, T.y0], re.atX(R.x1), re.atY(hb), [cx1 + G, hb], [cx1 + G - s, hb - s], [cx0 - G + s, hb - s], [cx0 - G, hb], le.atY(hb), le.atX(L.x0)];
    P.left = [[L.x0, L.y0 + c], [L.x0 + c, L.y0], [L.x1, L.y0], [L.x1, L.y1 - S], [L.x1 - W, L.y1], [L.x0 + c, L.y1], [L.x0, L.y1 - c]];
    P.right = [[R.x1, R.y0 + c], [R.x1 - c, R.y0], [R.x0, R.y0], [R.x0, R.y1 - S], [R.x0 + W, R.y1], [R.x1 - c, R.y1], [R.x1, R.y1 - c]];
    // Kammer (Mitte): oben parallel zu den Schultern des Kopfes, unten breiter, Kanten parallel zu den Schraegen der Seiten
    const sl = offLine([cx0 - G, hb], [cx0 - G + s, hb - s], G, [cx0 + 50, hb + 50]);
    const yt = K.y0, yb = L.y1, aTL = sl.atY(yt), aL = sl.atX(cx0);
    const ll = offLine([L.x1, L.y1 - S], [L.x1 - W, L.y1], G, [cx0 + 50, yb]);
    const rl = offLine([R.x0, R.y1 - S], [R.x0 + W, R.y1], G, [cx1 - 50, yb]);
    P.core = [aTL, [cx1 - (aTL[0] - cx0), yt], [cx1, aL[1]], rl.atX(cx1), rl.atY(yb), ll.atY(yb), ll.atX(cx0), aL];
    const ft = F.y0 + 16 * k;
    const lf = offLine([L.x0 + c, L.y1], [L.x0, L.y1 - c], G, [L.x0 - 50, L.y1 + 50]);
    const rf = offLine([R.x1 - c, R.y1], [R.x1, R.y1 - c], G, [R.x1 + 50, R.y1 + 50]);
    P.foot = [[F.x0, F.y1], lf.atX(L.x0), lf.atY(ft), rf.atY(ft), rf.atX(R.x1), [F.x1, F.y1]];
    tilesIn(P, K, cx0, cx1, aL[1], yb, offLine(P.core[6], P.core[5], TI0, [cx0 + 80, yb - 20]), rl);
    finish({ top: E0.top, left: E0.left, right: E0.right, foot: E0.foot }, P, lf, L.x0);
  }
  // Ansicht Apps: Mitte | rechts (Details oben = #pr, Zuletzt/Macher darunter = #pl) wie Stufe C des Monitors
  function drawTwo() {
    const T = box(E0.top), HX = 16 * k, F = box(E0.foot), K = box(E0.core), D = box(E0.right), Lo = box(E0.left);
    const R = { x0: D.x0, y0: D.y0, x1: D.x1, y1: Lo.y1 }, cx0 = K.x0, cx1 = K.x1, P = {};
    const hb = T.y1 - HX;
    const re = offLine([R.x1, R.y0 + c], [R.x1 - c, R.y0], G, [R.x1 + 50, R.y0 - 50]);
    P.top = [[T.x0, T.y0], [T.x1, T.y0], re.atX(R.x1), re.atY(hb), [cx1 + G, hb], [cx1 + G - s, hb - s], [T.x0, hb - s]];
    P.right = [[R.x1, D.y0 + c], [R.x1 - c, D.y0], [R.x0, D.y0], [R.x0, D.y1], [R.x1, D.y1]];
    P.left = [[R.x1, Lo.y0], [R.x0, Lo.y0], [R.x0, R.y1 - S], [R.x0 + W, R.y1], [R.x1 - c, R.y1], [R.x1, R.y1 - c]];
    const sl = offLine([cx1 + G, hb], [cx1 + G - s, hb - s], G, [cx1 - 50, hb + 50]);
    const yt = K.y0, yb = R.y1, aTR = sl.atY(yt), aR = sl.atX(cx1);
    const rl = offLine([R.x0, R.y1 - S], [R.x0 + W, R.y1], G, [cx1 - 50, yb]);
    P.core = [[cx0, yt], aTR, aR, rl.atX(cx1), rl.atY(yb), [cx0, yb]];
    const ft = F.y0 + 16 * k;
    const rf = offLine([R.x1 - c, R.y1], [R.x1, R.y1 - c], G, [R.x1 + 50, R.y1 + 50]);
    P.foot = [[F.x0, F.y1], [F.x0, ft], rf.atY(ft), rf.atX(R.x1), [F.x1, F.y1]];
    finish({ top: E0.top, left: E0.left, right: E0.right, foot: E0.foot }, P, { atX: () => [F.x0, ft], atY: () => [F.x0, ft] }, F.x0);
  }
  // Eck-Kacheln der Anmelde-Ansicht: unten Aussenkante parallel zur Schraege der Kammer, oben buendig in den Winkeln
  function tilesIn(P, K, cx0, cx1, yt, yb, lt, rlc) {
    const t = { tl: q('.ctile.tl'), tr: q('.ctile.tr'), bl: q('.ctile.bl'), br: q('.ctile.br') };
    if (!t.tl || !t.tl.offsetParent) return;
    const TH = 64 * k, TW = Math.min(250 * k, (cx1 - cx0) * .3), TI = TI0, TC = 16 * k;
    const rt = offLine(P.core[3], P.core[4], TI, [cx1 - 80, yb - 20]);
    const tb = yb - TI, tt = tb - TH;
    const LB = lt.atY(tb), LT = lt.atY(tt), RB = rt.atY(tb), RT = rt.atY(tt);
    P.bl = [LT, [LB[0] + TW - TC, tt], [LB[0] + TW, tt + TC], [LB[0] + TW, tb], LB];
    P.br = [[RB[0] - TW + TC, tt], RT, RB, [RB[0] - TW, tb], [RB[0] - TW, tt + TC]];
    const ut = yt + TI, ub = ut + TH, ul = cx0 + TI, ur = cx1 - TI;
    P.tl = [[ul, ut], [ul + TW, ut], [ul + TW, ub - TC], [ul + TW - TC, ub], [ul, ub]];
    P.tr = [[ur - TW, ut], [ur, ut], [ur, ub], [ur - TW + TC, ub], [ur - TW, ub - TC]];
    for (const n of ['tl', 'tr', 'bl', 'br']) {
      const e = t[n], p = P[n];
      const xs = p.map((v) => v[0]), ys = p.map((v) => v[1]), x0 = Math.min(...xs), x1 = Math.max(...xs), y0 = Math.min(...ys), y1 = Math.max(...ys);
      Object.assign(e.style, { left: `${x0 - K.x0}px`, top: `${y0 - K.y0}px`, right: 'auto', bottom: 'auto', width: `${x1 - x0}px`, height: `${y1 - y0}px` });
      e.style.clipPath = 'polygon(' + p.map(([x, y]) => `${(x - x0).toFixed(1)}px ${(y - y0).toFixed(1)}px`).join(',') + ')';
    }
  }
  function finish(E, P, lf, lx0) {
    const F = box(E.foot), ft = F.y0 + 16 * k;
    for (const n in E) clip(E[n], P[n]);
    const lv = q('.foot .live');
    if (lv) { const V = box(lv); clip(lv, [[F.x0, F.y1], lf.atX(lx0), lf.atY(ft), [V.x1, ft], [V.x1, F.y1]]); }
    const w = app.offsetWidth, h = app.offsetHeight;
    for (const sv of [under, over]) sv.setAttribute('viewBox', `0 0 ${w} ${h}`);
    under.innerHTML = `<path class="fill" d="${pathD(P.core)}"/>`;
    let o = '';
    for (const n in P) {
      const p = P[n];
      o += `<path class="ed" d="${pathD(p)}"/>`;
      for (let i = 0; i < p.length; i++) {
        const a = p[i], b = p[(i + 1) % p.length];
        if (Math.abs(a[0] - b[0]) > .5 && Math.abs(a[1] - b[1]) > .5) o += `<path class="dg" d="M${a[0].toFixed(1)},${a[1].toFixed(1)}L${b[0].toFixed(1)},${b[1].toFixed(1)}"/>`;
      }
    }
    over.innerHTML = o;
  }
  const redraw = () => requestAnimationFrame(draw);
  const ro = new ResizeObserver(redraw);
  for (const e of Object.values(E0)) ro.observe(e);
  ro.observe(app);
  new MutationObserver(redraw).observe(document.body, { attributes: true, attributeFilter: ['data-view'] });
  // Kacheln kommen mit jeder Ansicht neu (innerHTML): auf neue Kinder in der Mitte achten
  new MutationObserver(redraw).observe(E0.core, { childList: true, subtree: false });
  new MutationObserver(redraw).observe(q('#M'), { childList: true });
  mq.addEventListener('change', redraw);
  draw();
})();
