/* LiteWorldsQuest monOS, the same calls and answers as arcade-v1: arcade.theme for app pages (2026-11-28): the look the arcade window wears, so an app can wear it too,
   including themes made after the app was written. Loading this script is enough: it sets these CSS variables on the
   page's :root and keeps them current (the person switches theme, or light/dark), so CSS written with them follows
   every theme there is or will be:

     --arcade-bg --arcade-panel --arcade-panel-2 --arcade-ink --arcade-muted --arcade-line --arcade-faint
     --arcade-accent --arcade-accent-ink --arcade-accent-soft --arcade-warn-bg --arcade-warn-line --arcade-bad
     --arcade-font (a font stack) --arcade-size (px) --arcade-radius (px)

   and on <html>: data-arcade-theme (the theme's name, "" for the default look), data-arcade-layout (window, desktop or
   default) and data-arcade-scheme (light or dark), plus color-scheme.

     arcade.theme.get()   -> {name, layout, scheme, colors: {bg, panel, ...}, font, size, radius}  (the values now)
     arcade.theme.on(fn)  -> fn({...the same}) after every change; also an "arcade:theme" event on window

   Outside an arcade window (no parent answers in 3 s) the page keeps its own look: the variables are not set, so
   write them with a fallback: color: var(--arcade-ink, #1d231f). */
(function () {
  'use strict';
  window.arcade = window.arcade || {};
  if (window.arcade.theme) return;
  var KEYS = ['bg', 'panel', 'panel-2', 'ink', 'muted', 'line', 'faint', 'accent', 'accent-ink', 'accent-soft', 'warn-bg', 'warn-line', 'bad'];
  var HEX = /^#[0-9a-fA-F]{3,8}$/, FONT = /^[\w\s,"'.-]{1,200}$/;
  var seq = 0, waiting = {}, fns = [], set = null, now = null;
  var dark = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;

  function pick(t) {
    // The window gives both schemes; the page picks the one its own system asks for (the theme may have one only).
    var scheme = t.scheme === 'dark' || t.scheme === 'light' ? t.scheme : t.single ? 'light' : (dark && dark.matches ? 'dark' : 'light');
    var c = (scheme === 'dark' ? t.dark : t.light) || t.light || {};
    var colors = {};
    KEYS.forEach(function (k) { if (typeof c[k] === 'string' && HEX.test(c[k])) colors[k] = c[k]; });
    return {
      name: typeof t.name === 'string' ? t.name.slice(0, 60) : '', layout: ['window', 'desktop'].indexOf(t.layout) >= 0 ? t.layout : 'default',
      scheme: scheme, colors: colors, font: typeof t.font === 'string' && FONT.test(t.font) ? t.font : '',
      size: Math.min(18, Math.max(10, Number(t.size) || 14)), radius: Math.min(16, Math.max(0, Number(t.radius) >= 0 ? Number(t.radius) : 10))
    };
  }
  function apply() {
    if (!set) return;
    now = pick(set);
    var r = document.documentElement, s = r.style;
    KEYS.forEach(function (k) { if (now.colors[k]) s.setProperty('--arcade-' + k, now.colors[k]); else s.removeProperty('--arcade-' + k); });
    if (now.font) s.setProperty('--arcade-font', now.font); else s.removeProperty('--arcade-font');
    s.setProperty('--arcade-size', now.size + 'px');
    s.setProperty('--arcade-radius', now.radius + 'px');
    s.setProperty('color-scheme', now.scheme);
    r.setAttribute('data-arcade-theme', now.name);
    r.setAttribute('data-arcade-layout', now.layout);
    r.setAttribute('data-arcade-scheme', now.scheme);
    var copy = JSON.parse(JSON.stringify(now));
    fns.slice().forEach(function (fn) { try { fn(copy); } catch (err) { console.error(err); } });
    window.dispatchEvent(new CustomEvent('arcade:theme', { detail: copy }));
  }
  window.addEventListener('message', function (e) {
    if (e.source !== window.parent) return;
    var m = e.data || {};
    if (m.arcade !== 'theme') return;
    if (m.event) { set = m.theme || null; apply(); return; }
    var w = waiting[m.seq]; if (!w) return; delete waiting[m.seq]; clearTimeout(w.t);
    if (m.ok) { set = m.theme || null; apply(); w.resolve(now); } else w.reject(new Error(m.error || 'refused'));
  });
  if (dark && dark.addEventListener) dark.addEventListener('change', apply);

  function ask() {
    if (window.parent === window) return Promise.reject(new Error('no viewer: open this page in the arcade'));
    return new Promise(function (resolve, reject) {
      var s = ++seq;
      var t = setTimeout(function () { delete waiting[s]; reject(new Error('no viewer: nothing answered')); }, 3000);
      waiting[s] = { resolve: resolve, reject: reject, t: t };
      window.parent.postMessage({ arcade: 'theme', seq: s, op: 'get' }, '*');
    });
  }
  window.arcade.theme = {
    get: function () { return now ? Promise.resolve(JSON.parse(JSON.stringify(now))) : ask(); },
    on: function (fn) { fns.push(fn); return fn; },
    off: function (fn) { fns = fns.filter(function (f) { return f !== fn; }); }
  };
  ask().catch(function () { /* not in an arcade window: the page's own look */ });
})();
