// arcade.moonbrix (monOS): MoonBrix tokens and NFTs of the player, on Kotia. tokens() and nfts() need wallet access
// (arcade.access.wallet()); sending always shows a card in the arcade's own window, for every single transfer.
//   tokens()                         -> [{ticker, name, kind, decimals, free, offered, reserved}]  (amounts as text, smallest unit)
//   nfts({ticker, after})            -> [{ticker, from, to, state}]  ranges of the player, 500 at a time (after: [ticker, from])
//   nft(ticker, id)                  -> {holder, state, data: {grant, issuer, holder}} or null: always one NFT
//   property(ticker)                 -> {ticker, name, kind, decimals, total, owner} or null
//   send({ticker, amount, to})       -> {txid}   amount in the smallest unit, to: address or name.tld
//   sendNfts({ticker, from, to_id, to}) -> {txid}   the range from..to_id (one NFT: leave to_id out)
(function () {
  var seq = 0, waiting = {};
  window.addEventListener('message', function (e) {
    var m = e.data || {};
    if (e.source !== window.parent || m.arcade !== 'moonbrix' || !waiting[m.seq]) return;
    var w = waiting[m.seq]; delete waiting[m.seq];
    if (m.ok) w.resolve(m.result); else w.reject(new Error(m.error || 'refused'));
  });
  function ask(op, body, wait) {
    return new Promise(function (resolve, reject) {
      if (window.parent === window) { reject(new Error('no app window: open this page in the arcade')); return; }
      var n = ++seq, q = {};
      for (var k in body || {}) q[k] = body[k];
      if (typeof q.amount === 'bigint') q.amount = String(q.amount);
      waiting[n] = { resolve: resolve, reject: reject };
      setTimeout(function () { if (waiting[n]) { delete waiting[n]; reject(new Error('no app window answered')); } }, wait);
      q.arcade = 'moonbrix'; q.op = op; q.seq = n;
      window.parent.postMessage(q, '*');
    });
  }
  window.arcade = window.arcade || {};
  window.arcade.moonbrix = {
    tokens: function () { return ask('tokens', {}, 300000); },
    nfts: function (q) { return ask('nfts', q, 300000); },
    nft: function (ticker, id) { return ask('nft', { ticker: ticker, id: id }, 30000); },
    property: function (ticker) { return ask('property', { ticker: ticker }, 30000); },
    send: function (q) { return ask('send', q, 600000); },
    sendNfts: function (q) { return ask('sendNfts', q, 600000); }
  };
})();
