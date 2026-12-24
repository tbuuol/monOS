// ord-explorer: steht vorn in jeder HTML-Inschrift. Sie glaubt, auf einem ord-Server zu liegen, und fragt dort /content/...
// und /r/...; hier gibt es mehrere Ketten, also gehen diese Fragen an die, auf der sie eingeschrieben ist.
(() => {
  const own = document.currentScript, at = new URL(own.src), base = at.pathname.replace(/\/[^/]*$/, '');
  own.remove();
  const to = (u) => {
    try {
      const x = new URL(u, document.baseURI);
      if (x.origin === at.origin && /^\/(content|r|blockheight|blockhash|blocktime)(\/|$)/.test(x.pathname)) { x.pathname = base + x.pathname; return x.href; }
    } catch { /* so lassen */ }
    return u;
  };
  const get = window.fetch, open = XMLHttpRequest.prototype.open;
  window.fetch = function fetch(what, how) {
    if (what instanceof Request) { const n = to(what.url); return get.call(this, n === what.url ? what : new Request(n, what), how); }
    return get.call(this, to(String(what)), how);
  };
  XMLHttpRequest.prototype.open = function (how, what, ...rest) { return open.call(this, how, to(String(what)), ...rest); };
})();
