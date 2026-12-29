/* The signatures of Kotia's Q addresses: ML-DSA-44 (FIPS 204, empty context), checked by OpenSSL, as qKotia does in
 * src/pqkey.cpp. Only the check, no keys and no signing. OpenSSL is linked statically. */

#include <openssl/core_names.h>
#include <openssl/crypto.h>
#include <openssl/evp.h>
#include <openssl/opensslv.h>
#include <openssl/params.h>

#if OPENSSL_VERSION_NUMBER < 0x30500000L
#error "ML-DSA-44 needs OpenSSL 3.5 or later"
#endif

#define KEY_SIZE 1312
#define HASH_SIZE 32
#define SIGNATURE_SIZE 2420

/* Once before the first check. No settings from files, and nothing to clean up when the program ends. */
int kotia_mldsa44_init(void)
{
    return OPENSSL_init_crypto(OPENSSL_INIT_NO_LOAD_CONFIG | OPENSSL_INIT_NO_ATEXIT, NULL);
}

/* 1: the signature of this hash was made with the key that belongs to pubkey; 0: it was not. */
int kotia_mldsa44_verify(const unsigned char *pubkey, const unsigned char *hash, const unsigned char *signature)
{
    int valid = 0;
    EVP_PKEY *key = NULL;
    EVP_MD_CTX *ctx = NULL;
    OSSL_PARAM params[2];
    EVP_PKEY_CTX *import = EVP_PKEY_CTX_new_from_name(NULL, "ML-DSA-44", NULL);

    if (import == NULL)
        return 0;
    params[0] = OSSL_PARAM_construct_octet_string(OSSL_PKEY_PARAM_PUB_KEY, (void *)pubkey, KEY_SIZE);
    params[1] = OSSL_PARAM_construct_end();
    if (EVP_PKEY_fromdata_init(import) > 0 && EVP_PKEY_fromdata(import, &key, EVP_PKEY_PUBLIC_KEY, params) > 0
        && (ctx = EVP_MD_CTX_new()) != NULL
        && EVP_DigestVerifyInit(ctx, NULL, NULL, NULL, key) > 0)
        valid = EVP_DigestVerify(ctx, signature, SIGNATURE_SIZE, hash, HASH_SIZE) == 1;
    EVP_MD_CTX_free(ctx);
    EVP_PKEY_free(key);
    EVP_PKEY_CTX_free(import);
    return valid;
}
