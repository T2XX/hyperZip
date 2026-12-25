#include "hyperzip_lzma2.h"

#include "Alloc.h"
#include "Lzma2Dec.h"
#include "Lzma2Enc.h"

#include <stdlib.h>

typedef struct {
  ISeqInStream vt;
  HzReadFn fn;
  void *ctx;
  int err;
} HzInStream;

typedef struct {
  ISeqOutStream vt;
  HzWriteFn fn;
  void *ctx;
  int err;
} HzOutStream;

static SRes hz_in_read(ISeqInStreamPtr p, void *buf, size_t *size) {
  HzInStream *s = (HzInStream *)p;
  if (*size == 0) {
    return SZ_OK;
  }
  int err = 0;
  size_t n = s->fn(s->ctx, (uint8_t *)buf, *size, &err);
  *size = n;
  if (err != 0) {
    s->err = err;
    return SZ_ERROR_READ;
  }
  return SZ_OK;
}

static size_t hz_out_write(ISeqOutStreamPtr p, const void *buf, size_t size) {
  HzOutStream *s = (HzOutStream *)p;
  if (size == 0) {
    return 0;
  }
  int err = 0;
  size_t n = s->fn(s->ctx, (const uint8_t *)buf, size, &err);
  if (err != 0) {
    s->err = err;
    return 0;
  }
  return n;
}

static void hz_configure_props(
    CLzma2EncProps *props,
    uint32_t level,
    uint32_t dict_size,
    uint32_t threads,
    uint64_t block_size) {
  Lzma2EncProps_Init(props);
  uint32_t lv = level > 9 ? 9 : level;
  props->lzmaProps.level = (int)lv;
  if (dict_size > 0) {
    props->lzmaProps.dictSize = dict_size;
  }
  if (lv <= 2) {
    /* Fast mode: match 7-Zip -mx1 behavior (HC fast chain, 1 thread per block so MtCoder saturates all cores). */
    props->lzmaProps.algo = 0;
    props->lzmaProps.btMode = 0;
    props->lzmaProps.fb = 32;
    props->lzmaProps.numThreads = 1;
    props->blockSize = block_size > 0 ? block_size : ((uint64_t)1 << 20);
  } else {
    props->blockSize = block_size;
  }
  if (threads > 0) {
    props->numTotalThreads = (int)(threads > 64 ? 64 : threads);
  }
  Lzma2EncProps_Normalize(props);
}

int hz_lzma2_enc_prop(
    uint32_t level,
    uint32_t dict_size,
    uint32_t threads,
    uint64_t block_size,
    uint8_t *out_prop) {
  CLzma2EncHandle enc = Lzma2Enc_Create(&g_Alloc, &g_BigAlloc);
  if (!enc) {
    return SZ_ERROR_MEM;
  }
  CLzma2EncProps props;
  hz_configure_props(&props, level, dict_size, threads, block_size);
  SRes res = Lzma2Enc_SetProps(enc, &props);
  if (res == SZ_OK && out_prop) {
    *out_prop = Lzma2Enc_WriteProperties(enc);
  }
  Lzma2Enc_Destroy(enc);
  return (int)res;
}

typedef struct {
  ICompressProgress vt;
  const volatile uint8_t *cancel;
} HzProgress;

static SRes hz_progress_cb(ICompressProgressPtr p, UInt64 inSize, UInt64 outSize) {
  HzProgress *s = (HzProgress *)p;
  (void)inSize;
  (void)outSize;
  if (s->cancel && *s->cancel) {
    return SZ_ERROR_PROGRESS;
  }
  return SZ_OK;
}

int hz_lzma2_encode_stream(
    uint32_t level,
    uint32_t dict_size,
    uint32_t threads,
    uint64_t block_size,
    HzReadFn read_fn,
    void *read_ctx,
    HzWriteFn write_fn,
    void *write_ctx,
    const uint8_t *cancel_flag,
    uint8_t *out_prop) {
  CLzma2EncHandle enc = Lzma2Enc_Create(&g_Alloc, &g_BigAlloc);
  if (!enc) {
    return SZ_ERROR_MEM;
  }
  CLzma2EncProps props;
  hz_configure_props(&props, level, dict_size, threads, block_size);
  SRes res = Lzma2Enc_SetProps(enc, &props);
  if (res != SZ_OK) {
    Lzma2Enc_Destroy(enc);
    return (int)res;
  }
  if (out_prop) {
    *out_prop = Lzma2Enc_WriteProperties(enc);
  }

  HzInStream in_s;
  in_s.vt.Read = hz_in_read;
  in_s.fn = read_fn;
  in_s.ctx = read_ctx;
  in_s.err = 0;

  HzOutStream out_s;
  out_s.vt.Write = hz_out_write;
  out_s.fn = write_fn;
  out_s.ctx = write_ctx;
  out_s.err = 0;

  HzProgress prog;
  prog.vt.Progress = hz_progress_cb;
  prog.cancel = cancel_flag;

  res = Lzma2Enc_Encode2(enc, &out_s.vt, NULL, NULL, &in_s.vt, NULL, 0, &prog.vt);
  Lzma2Enc_Destroy(enc);
  return (int)res;
}

struct HzLzma2Dec {
  CLzma2Dec state;
};

HzLzma2Dec *hz_lzma2_dec_create(uint8_t prop, int *out_err) {
  HzLzma2Dec *dec = (HzLzma2Dec *)malloc(sizeof(HzLzma2Dec));
  if (!dec) {
    if (out_err) {
      *out_err = SZ_ERROR_MEM;
    }
    return NULL;
  }
  Lzma2Dec_Construct(&dec->state);
  SRes res = Lzma2Dec_Allocate(&dec->state, prop, &g_Alloc);
  if (res != SZ_OK) {
    if (out_err) {
      *out_err = (int)res;
    }
    free(dec);
    return NULL;
  }
  Lzma2Dec_Init(&dec->state);
  if (out_err) {
    *out_err = SZ_OK;
  }
  return dec;
}

void hz_lzma2_dec_destroy(HzLzma2Dec *dec) {
  if (!dec) {
    return;
  }
  Lzma2Dec_Free(&dec->state, &g_Alloc);
  free(dec);
}

int hz_lzma2_dec_decode(
    HzLzma2Dec *dec,
    uint8_t *dst,
    size_t *dst_len,
    const uint8_t *src,
    size_t *src_len,
    int *out_status) {
  ELzmaStatus status = LZMA_STATUS_NOT_SPECIFIED;
  SizeT dlen = *dst_len;
  SizeT slen = *src_len;
  SRes res = Lzma2Dec_DecodeToBuf(
      &dec->state, dst, &dlen, src, &slen, LZMA_FINISH_ANY, &status);
  *dst_len = (size_t)dlen;
  *src_len = (size_t)slen;
  if (out_status) {
    if (status == LZMA_STATUS_FINISHED_WITH_MARK) {
      *out_status = 1;
    } else if (status == LZMA_STATUS_NEEDS_MORE_INPUT) {
      *out_status = 2;
    } else {
      *out_status = 0;
    }
  }
  return (int)res;
}
