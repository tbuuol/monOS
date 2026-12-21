// Huelle um mweb.wasm (secp256k1-zkp aus Litecoin, glue.c): Range-Proofs, MWEB-Schnorr-Signaturen, Pedersen.
// Nur Bytes rein/raus; jeder Aufruf gibt seinen Speicher danach wieder frei (mw_reset).
let X = null;

/** wasm: Bytes der Datei (Node) oder URL (Browser) */
export async function load(src) {
  if (X) return;
  const imports = { env: { fail: (c) => { throw new Error(`secp256k1-zkp: internal error ${c}`); } } };
  const bytes = src instanceof Uint8Array || src instanceof ArrayBuffer ? src : await (await fetch(src)).arrayBuffer();
  const r = await WebAssembly.instantiate(bytes, imports);
  X = (r.instance || r).exports;
  if (!X.mw_init()) throw new Error('secp256k1-zkp: init failed');
}

function call(fn) {
  try { return fn(); } finally { X.mw_reset(); }
}
function put(b) {
  const p = X.mw_malloc(Math.max(1, b.length));
  new Uint8Array(X.memory.buffer, p, b.length).set(b);
  return p;
}
const out = (n) => X.mw_malloc(n);
const get = (p, n) => new Uint8Array(X.memory.buffer, p, n).slice();
const need = (b, n, what) => { if (!(b instanceof Uint8Array) || b.length !== n) throw new Error(`${what}: ${n} bytes`); };

/** Commitment::Blinded(blind, v): 33 Bytes */
export function commit(blind, v) {
  need(blind, 32, 'blind');
  return call(() => { const o = out(33); if (!X.mw_commit(o, put(blind), BigInt(v))) throw new Error('commit failed'); return get(o, 33); });
}
/** Pedersen::BlindSwitch(blind, v) */
export function blindSwitch(blind, v) {
  need(blind, 32, 'blind');
  return call(() => { const o = out(32); if (!X.mw_blind_switch(o, put(blind), BigInt(v))) throw new Error('blind_switch failed'); return get(o, 32); });
}
/** PublicKey::From(Commitment) */
export function commitToPubkey(c) {
  need(c, 33, 'commitment');
  return call(() => { const o = out(33); if (!X.mw_commit_to_pubkey(o, put(c))) throw new Error('commitment_to_pubkey failed'); return get(o, 33); });
}
/** Bulletproofs::Generate(value, blind, nonce, message, extra): 675 Bytes */
export function prove(v, blind, nonce, message, extra) {
  need(blind, 32, 'blind'); need(nonce, 32, 'nonce'); need(message, 32, 'message');
  return call(() => {
    const o = out(675);
    if (!X.mw_prove(o, BigInt(v), put(blind), put(nonce), put(extra), extra.length, put(message))) throw new Error('range proof failed');
    return get(o, 675);
  });
}
export function verifyProof(proof, c, extra) {
  return call(() => X.mw_verify_proof(put(proof), proof.length, put(c), put(extra), extra.length) === 1);
}
export function rewind(proof, c, nonce, extra) {
  return call(() => { const o = out(32); return X.mw_rewind(o, put(proof), proof.length, put(c), put(nonce), put(extra), extra.length) ? get(o, 32) : null; });
}
/** Schnorr::Sign(key, msg32): 64 Bytes */
export function sign(key, msg) {
  need(key, 32, 'key'); need(msg, 32, 'message');
  return call(() => { const o = out(64); if (!X.mw_sign(o, put(msg), put(key))) throw new Error('sign failed'); return get(o, 64); });
}
export function verifySig(sig, msg, pub) {
  return call(() => X.mw_verify_sig(put(sig), put(msg), put(pub)) === 1);
}
/** Summe pos - neg von Commitments (je 33 Bytes) */
export function commitSum(pos, neg) {
  return call(() => {
    const p = new Uint8Array(33 * pos.length), n = new Uint8Array(33 * neg.length);
    pos.forEach((c, i) => p.set(c, 33 * i)); neg.forEach((c, i) => n.set(c, 33 * i));
    const o = out(33);
    if (!X.mw_commit_sum(o, put(p), pos.length, put(n), neg.length)) throw new Error('commit_sum failed');
    return get(o, 33);
  });
}
