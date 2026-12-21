/* MWEB-Pruefung fuer chaind: duenne Huellen um secp256k1-zkp aus Litecoin (secp256k1-zkp/, unveraendert aus
   litecoin-24 src/secp256k1). build.rs benennt alle secp256k1_*-Symbole in mwzkp_secp256k1_* um, damit sie nicht mit
   der secp256k1 von bitcoinconsensus zusammenstossen. Aufrufe wie libmw (Bulletproofs.cpp, Schnorr.cpp,
   ConversionUtil.cpp, Pedersen.cpp). Der Kontext ist nach mwz_init nur noch zum Lesen da (mehrere Threads duerfen). */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "secp256k1-zkp/include/secp256k1.h"
#include "secp256k1-zkp/include/secp256k1_generator.h"
#include "secp256k1-zkp/include/secp256k1_commitment.h"
#include "secp256k1-zkp/include/secp256k1_bulletproofs.h"
#include "secp256k1-zkp/include/secp256k1_schnorrsig.h"

static secp256k1_context *ctx;
static secp256k1_bulletproof_generators *gens;
#define SCRATCH (8u << 20)

int mwz_init(void) {
  if (ctx) return 1;
  ctx = secp256k1_context_create(SECP256K1_CONTEXT_SIGN | SECP256K1_CONTEXT_VERIFY);
  gens = secp256k1_bulletproof_generators_create(ctx, &secp256k1_generator_const_g, 256);
  return ctx && gens;
}

static int pub_parse(secp256k1_pubkey *p, const unsigned char *in33) { return secp256k1_ec_pubkey_parse(ctx, p, in33, 33); }
static int pub_ser(unsigned char *out33, const secp256k1_pubkey *p) { size_t l = 33; return secp256k1_ec_pubkey_serialize(ctx, out33, &l, p, SECP256K1_EC_COMPRESSED); }

int mwz_pubkey_valid(const unsigned char *in33) { secp256k1_pubkey p; return pub_parse(&p, in33); }

int mwz_commit(unsigned char *out33, const unsigned char *blind32, uint64_t value) {
  secp256k1_pedersen_commitment c;
  if (!secp256k1_pedersen_commit(ctx, &c, blind32, value, &secp256k1_generator_const_h, &secp256k1_generator_const_g)) return 0;
  return secp256k1_pedersen_commitment_serialize(ctx, out33, &c);
}

int mwz_commit_to_pubkey(unsigned char *out33, const unsigned char *commit33) {
  secp256k1_pedersen_commitment c;
  secp256k1_pubkey p;
  if (!secp256k1_pedersen_commitment_parse(ctx, &c, commit33) || !secp256k1_pedersen_commitment_to_pubkey(ctx, &p, &c)) return 0;
  return pub_ser(out33, &p);
}

/* pos - neg (je 33 Bytes); 0 auch, wenn die Summe unendlich ist */
int mwz_commit_sum(unsigned char *out33, const unsigned char *pos, size_t npos, const unsigned char *neg, size_t nneg) {
  secp256k1_pedersen_commitment *c = malloc(sizeof(*c) * (npos + nneg + 1)), o;
  const secp256k1_pedersen_commitment **pp = malloc(sizeof(*pp) * (npos + 1)), **nn = malloc(sizeof(*nn) * (nneg + 1));
  int r = c && pp && nn;
  for (size_t i = 0; r && i < npos; i++) { r = secp256k1_pedersen_commitment_parse(ctx, &c[i], pos + 33 * i); pp[i] = &c[i]; }
  for (size_t i = 0; r && i < nneg; i++) { r = secp256k1_pedersen_commitment_parse(ctx, &c[npos + i], neg + 33 * i); nn[i] = &c[npos + i]; }
  if (r) r = secp256k1_pedersen_commit_sum(ctx, &o, pp, npos, nn, nneg);
  if (r) r = secp256k1_pedersen_commitment_serialize(ctx, out33, &o);
  free(c); free(pp); free(nn);
  return r;
}

/* P*k (+ Q, wenn q33 nicht NULL) */
int mwz_pub_mul_add(unsigned char *out33, const unsigned char *p33, const unsigned char *k32, const unsigned char *q33) {
  secp256k1_pubkey p, q, o;
  const secp256k1_pubkey *two[2] = { &p, &q };
  if (!pub_parse(&p, p33) || !secp256k1_ec_pubkey_tweak_mul(ctx, &p, k32)) return 0;
  if (!q33) return pub_ser(out33, &p);
  if (!pub_parse(&q, q33) || !secp256k1_ec_pubkey_combine(ctx, &o, two, 2)) return 0;
  return pub_ser(out33, &o);
}

/* Summe von n Pubkeys (je 33 Bytes) */
int mwz_pub_sum(unsigned char *out33, const unsigned char *keys, size_t n) {
  secp256k1_pubkey *k = malloc(sizeof(*k) * (n + 1)), o;
  const secp256k1_pubkey **pk = malloc(sizeof(*pk) * (n + 1));
  int r = k && pk && n > 0;
  for (size_t i = 0; r && i < n; i++) { r = pub_parse(&k[i], keys + 33 * i); pk[i] = &k[i]; }
  if (r) r = secp256k1_ec_pubkey_combine(ctx, &o, pk, n);
  if (r) r = pub_ser(out33, &o);
  free(k); free(pk);
  return r;
}

int mwz_pub_from_secret(unsigned char *out33, const unsigned char *k32) {
  secp256k1_pubkey p;
  return secp256k1_ec_pubkey_create(ctx, &p, k32) && pub_ser(out33, &p);
}

/* Schnorr::Verify: ein Eintrag im Batch, wie libmw */
int mwz_verify_sig(const unsigned char *sig64, const unsigned char *msg32, const unsigned char *pub33) {
  secp256k1_pubkey p;
  if (!pub_parse(&p, pub33)) return 0;
  secp256k1_scratch_space *s = secp256k1_scratch_space_create(ctx, 64 * 1024);
  const unsigned char *sigs[1] = { sig64 };
  const unsigned char *msgs[1] = { msg32 };
  const secp256k1_pubkey *pubs[1] = { &p };
  int r = s && secp256k1_schnorrsig_verify_batch(ctx, s, sigs, msgs, pubs, 1) == 1;
  if (s) secp256k1_scratch_space_destroy(ctx, s);
  return r;
}

/* Bulletproofs::BatchVerify fuer einen Beweis (64 Bit, Generator H, extra = serialisierte OutputMessage) */
int mwz_verify_proof(const unsigned char *proof, size_t len, const unsigned char *commit33, const unsigned char *extra, size_t extra_len) {
  secp256k1_pedersen_commitment c;
  if (!secp256k1_pedersen_commitment_parse(ctx, &c, commit33)) return 0;
  secp256k1_scratch_space *s = secp256k1_scratch_space_create(ctx, SCRATCH);
  int r = s && secp256k1_bulletproof_rangeproof_verify(ctx, s, gens, proof, len, 0, &c, 1, 64, &secp256k1_generator_const_h, extra, extra_len) == 1;
  if (s) secp256k1_scratch_space_destroy(ctx, s);
  return r;
}
