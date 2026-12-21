/* MWEB-Kryptografie fuer den Browser: genau der secp256k1-zkp-Code aus Litecoin (litecoin-24/src/secp256k1, Module
   generator, commitment, bulletproofs, schnorrsig), als WebAssembly. Nur duenne Huellen; JavaScript legt Puffer mit
   malloc an und gibt nach jedem Aufruf mit mw_reset alles wieder frei. Aufrufe wie in libmw (Bulletproofs.cpp,
   Schnorr.cpp, Pedersen.cpp, ConversionUtil.cpp). */
#include <stdint.h>
#include <stdlib.h>
#include <secp256k1.h>
#include <secp256k1_generator.h>
#include <secp256k1_commitment.h>
#include <secp256k1_bulletproofs.h>
#include <secp256k1_schnorrsig.h>

#define EXPORT(n) __attribute__((export_name(#n)))
__attribute__((import_module("env"), import_name("fail"))) _Noreturn void js_fail(int code);

void secp256k1_default_illegal_callback_fn(const char *str, void *data) { (void)str; (void)data; js_fail(3); }
void secp256k1_default_error_callback_fn(const char *str, void *data) { (void)str; (void)data; js_fail(4); }

/* libmw secp256k1-zkp.h, Quelle dort: rust-secp256k1-zkp constants.rs (J als secp256k1_pubkey, interne Form) */
static const secp256k1_pubkey GENERATOR_J_PUB = { {
    0x5f, 0x15, 0x21, 0x36, 0x93, 0x93, 0x01, 0x2a, 0x8d, 0x8b, 0x39, 0x7e, 0x9b, 0xf4, 0x54, 0x29,
    0x2f, 0x5a, 0x1b, 0x3d, 0x38, 0x85, 0x16, 0xc2, 0xf3, 0x03, 0xfc, 0x95, 0x67, 0xf5, 0x60, 0xb8,
    0x3a, 0xc4, 0xc5, 0xa6, 0xdc, 0xa2, 0x01, 0x59, 0xfc, 0x56, 0xcf, 0x74, 0x9a, 0xa6, 0xa5, 0x65,
    0x31, 0x6a, 0xa5, 0x03, 0x74, 0x42, 0x3f, 0x42, 0x53, 0x8f, 0xaa, 0x2c, 0xd3, 0x09, 0x3f, 0xa4
} };

static secp256k1_context *ctx;
static secp256k1_bulletproof_generators *gens;
/* Bulletproofs.cpp: 64 Bit, 675 Bytes; Kratzspeicher fuer EINEN Beweis (libmw nimmt 256 MiB fuer Batches) */
#define SCRATCH (8u << 20)

uintptr_t mw_mark(void);

EXPORT(mw_init) int mw_init(void) {
  if (ctx) return 1;
  ctx = secp256k1_context_create(SECP256K1_CONTEXT_SIGN | SECP256K1_CONTEXT_VERIFY);
  gens = secp256k1_bulletproof_generators_create(ctx, &secp256k1_generator_const_g, 256);   /* Context.h */
  mw_mark();
  return ctx && gens;
}

static int commit_parse(secp256k1_pedersen_commitment *c, const unsigned char *in33) { return secp256k1_pedersen_commitment_parse(ctx, c, in33); }

/* Commitment::Blinded: r*G + v*H, 33 Bytes */
EXPORT(mw_commit) int mw_commit(unsigned char *out33, const unsigned char *blind32, uint64_t value) {
  secp256k1_pedersen_commitment c;
  if (!secp256k1_pedersen_commit(ctx, &c, blind32, value, &secp256k1_generator_const_h, &secp256k1_generator_const_g)) return 0;
  return secp256k1_pedersen_commitment_serialize(ctx, out33, &c);
}

/* Pedersen::BlindSwitch */
EXPORT(mw_blind_switch) int mw_blind_switch(unsigned char *out32, const unsigned char *blind32, uint64_t value) {
  return secp256k1_blind_switch(ctx, out32, blind32, value, &secp256k1_generator_const_h, &secp256k1_generator_const_g, &GENERATOR_J_PUB);
}

/* PublicKey::From(Commitment): ConversionUtil, komprimiert 33 Bytes */
EXPORT(mw_commit_to_pubkey) int mw_commit_to_pubkey(unsigned char *out33, const unsigned char *commit33) {
  secp256k1_pedersen_commitment c;
  secp256k1_pubkey p;
  size_t len = 33;
  if (!commit_parse(&c, commit33) || !secp256k1_pedersen_commitment_to_pubkey(ctx, &p, &c)) return 0;
  return secp256k1_ec_pubkey_serialize(ctx, out33, &len, &p, SECP256K1_EC_COMPRESSED);
}

/* Bulletproofs::Generate */
EXPORT(mw_prove) int mw_prove(unsigned char *proof675, uint64_t value, const unsigned char *blind32, const unsigned char *nonce32,
                              const unsigned char *extra, size_t extra_len, const unsigned char *message32) {
  size_t len = 675;
  secp256k1_scratch_space *s = secp256k1_scratch_space_create(ctx, SCRATCH);
  const unsigned char *blinds[1] = { blind32 };
  int r = secp256k1_bulletproof_rangeproof_prove(ctx, s, gens, proof675, &len, 0, 0, 0, &value, 0, blinds, 0, 1,
                                                 &secp256k1_generator_const_h, 64, nonce32, 0, extra, extra_len, message32);
  secp256k1_scratch_space_destroy(ctx, s);
  return r == 1 && len == 675;
}

/* Bulletproofs::BatchVerify fuer einen Beweis */
EXPORT(mw_verify_proof) int mw_verify_proof(const unsigned char *proof, size_t len, const unsigned char *commit33, const unsigned char *extra, size_t extra_len) {
  secp256k1_pedersen_commitment c;
  if (!commit_parse(&c, commit33)) return 0;
  secp256k1_scratch_space *s = secp256k1_scratch_space_create(ctx, SCRATCH);
  int r = secp256k1_bulletproof_rangeproof_verify(ctx, s, gens, proof, len, 0, &c, 1, 64, &secp256k1_generator_const_h, extra, extra_len);
  secp256k1_scratch_space_destroy(ctx, s);
  return r == 1;
}

/* Bulletproofs::Rewind (nur fuer Tests: der eigene Beweis gibt die Nachricht zurueck) */
EXPORT(mw_rewind) int mw_rewind(unsigned char *message32, const unsigned char *proof, size_t len, const unsigned char *commit33, const unsigned char *nonce32,
                                const unsigned char *extra, size_t extra_len) {
  secp256k1_pedersen_commitment c;
  size_t mlen = 32;
  if (!commit_parse(&c, commit33)) return 0;
  return secp256k1_bulletproof_rangeproof_rewind(ctx, message32, &mlen, 0, 0, proof, len, 0, &c, &secp256k1_generator_const_h, nonce32, 0, extra, extra_len) == 1 && mlen == 32;
}

/* Schnorr::Sign */
EXPORT(mw_sign) int mw_sign(unsigned char *sig64, const unsigned char *msg32, const unsigned char *key32) {
  return secp256k1_schnorrsig_sign_mweb(ctx, sig64, 0, msg32, key32, 0, 0);
}

/* Schnorr::Verify (ein Eintrag im Batch, wie libmw) */
EXPORT(mw_verify_sig) int mw_verify_sig(const unsigned char *sig64, const unsigned char *msg32, const unsigned char *pub33) {
  secp256k1_pubkey p;
  if (!secp256k1_ec_pubkey_parse(ctx, &p, pub33, 33)) return 0;
  secp256k1_scratch_space *s = secp256k1_scratch_space_create(ctx, 64 * 1024);
  const unsigned char *sigs[1] = { sig64 };
  const unsigned char *msgs[1] = { msg32 };
  const secp256k1_pubkey *pubs[1] = { &p };
  int r = secp256k1_schnorrsig_verify_batch(ctx, s, sigs, msgs, pubs, 1);
  secp256k1_scratch_space_destroy(ctx, s);
  return r == 1;
}

/* Summe von Commitments (KernelSumValidator-Selbstpruefung): pos - neg, 33 Bytes */
EXPORT(mw_commit_sum) int mw_commit_sum(unsigned char *out33, const unsigned char *pos, size_t npos, const unsigned char *neg, size_t nneg) {
  secp256k1_pedersen_commitment p[16], n[16], o;
  const secp256k1_pedersen_commitment *pp[16], *nn[16];
  if (npos > 16 || nneg > 16) return 0;
  for (size_t i = 0; i < npos; i++) { if (!commit_parse(&p[i], pos + 33 * i)) return 0; pp[i] = &p[i]; }
  for (size_t i = 0; i < nneg; i++) { if (!commit_parse(&n[i], neg + 33 * i)) return 0; nn[i] = &n[i]; }
  if (!secp256k1_pedersen_commit_sum(ctx, &o, pp, npos, nn, nneg)) return 0;
  return secp256k1_pedersen_commitment_serialize(ctx, out33, &o);
}

EXPORT(mw_malloc) void *mw_malloc(size_t n) { return malloc(n); }
