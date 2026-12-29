// ML-DSA-44 (FIPS 204) fuer die Q-Adressen von Kotia ("Quantum Q", qKotia doc/p2mr.md und doc/mnemonic.md; Nutzer 2026-12-29).
// Die Schluessel entstehen im Browser aus den 12 Woertern und verlassen ihn nie: der private Schluessel des Pfads m/204'/10'/0'/0'/n'
// (32 Bytes) ist der Samen des Schluesselpaars.
//
// Gebuendelt mit esbuild aus @noble/post-quantum 0.8.1 mit seinem eigenen @noble/hashes 2.5.1 (MIT, Paul Miller), getrennt von crypto.js:
// arcade/mldsa.js = esbuild mldsa.js --bundle --format=esm --minify (chroot /work/admin-js/pq). Laut dem Autor ist die Bibliothek noch nicht
// unabhaengig geprueft; darum geht hier keine Unterschrift hinaus, die nicht gleich danach selbst geprueft wurde.
import { ml_dsa44 } from '@noble/post-quantum/ml-dsa.js';

/** Das Schluesselpaar aus dem Samen: {pub: 1312 Bytes, secret: 2560 Bytes} */
export function keys(seed) {
  const k = ml_dsa44.keygen(seed);
  return { pub: k.publicKey, secret: k.secretKey };
}
/** Die Unterschrift (2420 Bytes) ueber `hash`: reines ML-DSA mit leerem Zusatz, wie Kotia Core sie prueft */
export function sign(hash, k) {
  const sig = ml_dsa44.sign(hash, k.secret);
  if (sig.length !== 2420 || !ml_dsa44.verify(sig, hash, k.pub)) throw new Error('The signature did not pass its own check – nothing signed. Please try again.');
  return sig;
}
export const verify = (sig, hash, pub) => ml_dsa44.verify(sig, hash, pub);
