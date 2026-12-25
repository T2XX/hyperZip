#ifndef HYPERZIP_LZMA2_H
#define HYPERZIP_LZMA2_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef size_t (*HzReadFn)(void *ctx, uint8_t *buf, size_t max_len, int *err);
typedef size_t (*HzWriteFn)(void *ctx, const uint8_t *buf, size_t len, int *err);

/* Compute the 1-byte LZMA2 property byte for the given level and optional dict size (0 = default). */
int hz_lzma2_enc_prop(
    uint32_t level,
    uint32_t dict_size,
    uint32_t threads,
    uint64_t block_size,
    uint8_t *out_prop);

/* Encode a full stream with official LZMA SDK Lzma2Enc (uses LzFindMt + MtCoder). Returns SZ_OK (0) on success. */
int hz_lzma2_encode_stream(
    uint32_t level,
    uint32_t dict_size,
    uint32_t threads,
    uint64_t block_size,
    HzReadFn read_fn,
    void *read_ctx,
    HzWriteFn write_fn,
    void *write_ctx,
    uint8_t *out_prop);

/* Streaming decoder handle */
typedef struct HzLzma2Dec HzLzma2Dec;

HzLzma2Dec *hz_lzma2_dec_create(uint8_t prop, int *out_err);
void hz_lzma2_dec_destroy(HzLzma2Dec *dec);

/*
 * Decode from src[0..*src_len] into dst[0..*dst_len].
 * Updates *src_len and *dst_len to bytes consumed/produced.
 * Sets *out_status:
 *   0 = NOT_FINISHED
 *   1 = FINISHED_WITH_MARK
 *   2 = NEEDS_MORE_INPUT
 * Returns SZ_OK (0) on success.
 */
int hz_lzma2_dec_decode(
    HzLzma2Dec *dec,
    uint8_t *dst,
    size_t *dst_len,
    const uint8_t *src,
    size_t *src_len,
    int *out_status);

#ifdef __cplusplus
}
#endif

#endif
