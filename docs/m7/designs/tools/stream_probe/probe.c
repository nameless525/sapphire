// Offline fixture encoder and bounded one-shot decoder for M7.
#define _DEFAULT_SOURCE
#define ZSTD_STATIC_LINKING_ONLY
#include <zstd.h>
#include <zdict.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "failed line %d  %s\n", __LINE__, #x); exit(1); } } while (0)
enum { CAP = 65536, LIMIT = 65250, CUT = 65248, START = 256 + 24576 + 8192 };
typedef unsigned char byte;
static const unsigned id[] = {0x53415031, 0x53415032};
static const size_t extent[] = {16384, 12288};
static const byte *rom[2];
static const ZSTD_DDict *dict[2];
static byte *gather;
static ZSTD_DCtx *decoder;
static ZSTD_CCtx *encoder;
static _Alignas(64) byte tables[2][CAP], ctx[2*CAP], out[CAP], stage[CAP];
// Inputs, training scratch, oversize comparison and readback are test equipment.
static byte raw[CAP], stored[ZSTD_COMPRESSBOUND(CAP)];

static void noise(byte *p, size_t n, uint32_t seed) {
    for (size_t i = 0; i < n; ++i) {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        p[i] = (byte)seed;
    }
}

static void prepare(void) {
    byte *seg = mmap(NULL, CAP, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
    gather = mmap(NULL, CAP, PROT_READ, MAP_ANON | MAP_PRIVATE, -1, 0);
    CHECK(seg != MAP_FAILED && gather != MAP_FAILED);
    size_t offset = START;
    for (unsigned i = 0; i < 2; ++i) {
        size_t n = extent[i], sizes[128];
        noise(raw, n, id[i]);
        for (size_t j = 0; j < 128; ++j) {
            sizes[j] = 512;
            memcpy(stored + j*512, raw + (j*157) % (n-512), 512);
        }
        ZDICT_params_t params = {3, 0, id[i]};
        CHECK(ZDICT_finalizeDictionary(seg+offset, n, raw, n, stored, sizes, 128, params) == n);
        rom[i] = seg + offset;
        offset += n;
    }
    CHECK(offset + 3840 == CAP);
    CHECK(mprotect(seg, CAP, PROT_READ) == 0);  // Pinned until process exit.
    for (unsigned i = 0; i < 2; ++i) {
        size_t n = extent[i], need = ZSTD_estimateDDictSize(n, ZSTD_dlm_byRef);
        CHECK(need && need <= sizeof tables[i]);
        CHECK(ZSTD_getDictID_fromDict(rom[i], n) == id[i]);
        ZSTD_DDict *heap = ZSTD_createDDict_byReference(rom[i], n);
        CHECK(heap && ZSTD_sizeof_DDict(heap) == need);
        CHECK(ZSTD_freeDDict(heap) == 0);
        CHECK(!ZSTD_initStaticDDict(tables[i], need-1, rom[i], n, ZSTD_dlm_byRef, ZSTD_dct_fullDict));
        dict[i] = ZSTD_initStaticDDict(tables[i], need, rom[i], n, ZSTD_dlm_byRef, ZSTD_dct_fullDict);
        CHECK(dict[i] && ZSTD_getDictID_fromDDict(dict[i]) == id[i]);
        CHECK(ZSTD_sizeof_DDict(dict[i]) == need);
    }
    size_t need = ZSTD_estimateDCtxSize();
    CHECK(need && need <= sizeof ctx && !ZSTD_initStaticDCtx(ctx, need-1));
    decoder = ZSTD_initStaticDCtx(ctx, need);
    CHECK(decoder && ZSTD_sizeof_DCtx(decoder) == need);
}

static size_t encode(unsigned i, size_t n) {
    size_t z = ZSTD_compress_usingDict(encoder, stored, sizeof stored, raw, n, rom[i], extent[i], 3);
    CHECK(!ZSTD_isError(z) && z <= ZSTD_compressBound(n));
    return z;
}

static int valid(unsigned i, size_t z, size_t n) {
    ZSTD_frameHeader h;
    return z && z <= CAP && n && n <= CAP &&
        !ZSTD_getFrameHeader(&h, stored, z) && h.frameType == ZSTD_frame &&
        h.dictID == id[i] && h.windowSize && h.windowSize <= CAP && h.frameContentSize == n &&
        ZSTD_findFrameCompressedSize(stored, z) == z;
}

static void roundtrip(unsigned i, size_t z, size_t n) {
    CHECK(valid(i, z, n) && !valid(1-i, z, n) && !valid(i, z-1, n) && !valid(i, z+1, n));
    CHECK(!valid(i, z, n+1));
    CHECK(!mprotect(gather, CAP, PROT_READ | PROT_WRITE));
    memcpy(gather, stored, z);
    CHECK(!mprotect(gather, CAP, PROT_READ));
    memset(out, 0xa5, CAP);
    CHECK(ZSTD_decompress_usingDDict(decoder, out, n, gather, z, dict[i]) == n);
    CHECK(!memcmp(raw, out, n));
    if (n < CAP) CHECK(out[n] == 0xa5);
    // Isolated buffer copy at offset zero. Only the test reads the result.
    size_t end = (n + 3) & ~(size_t)3;
    memset(stage, 0xa5, CAP);
    memcpy(stage, out, n);
    memset(stage + n, 0, end - n);
    CHECK(!memcmp(raw, stage, n));
    for (size_t j = n; j < end; ++j) CHECK(!stage[j]);
    if (end < CAP) CHECK(stage[end] == 0xa5);
}

int main(void) {
    CHECK(ZSTD_VERSION_NUMBER == 10507 && ZSTD_versionNumber() == 10507);
    prepare();
    encoder = ZSTD_createCCtx();
    CHECK(encoder);
    for (size_t n = 1; n <= LIMIT; ++n) CHECK(ZSTD_compressBound(n) <= CAP);
    CHECK(ZSTD_compressBound(LIMIT) == CAP && ZSTD_compressBound(LIMIT+1) == CAP+1);
    noise(raw, CAP, 42);
    size_t over = encode(1, CAP);
    CHECK(over > CAP && !valid(1, over, CAP));
    CHECK(ZSTD_isError(ZSTD_compress_usingDict(encoder, stored, CAP, raw, CAP, rom[1], extent[1], 3)));
    // Reuse the encoder's single-segment frame header. Emit a raw block
    // and a final repeated-byte block that together occupy exactly CAP.
    ZSTD_frameHeader h;
    CHECK(encode(1, CAP) == over && !ZSTD_getFrameHeader(&h, stored, over));
    CHECK(!h.checksumFlag && h.headerSize + 3 + CAP == over);
    size_t run = h.headerSize + 7;
    CHECK(run < 32);
    unsigned block = (CAP-run) << 3;
    for (unsigned j = 0; j < 3; ++j) stored[h.headerSize+j] = (byte)(block >> (8*j));
    memcpy(stored+h.headerSize+3, raw, CAP-run);
    stored[CAP-4] = (byte)((run << 3) | 3);
    memset(stored+CAP-3, 0, 3);
    memset(raw+CAP-run, 0, run);
    roundtrip(1, CAP, CAP);
    const size_t lengths[] = {1, 2, 3, 4, 255, 256, 257, CUT, LIMIT};
    size_t full = 0, aligned = 0;
    for (unsigned i = 0; i < 2; ++i) {
        noise(raw, CAP, 42);
        for (size_t j = 0; j < sizeof lengths / sizeof *lengths; ++j) {
            size_t n = lengths[j], z = encode(i, n);
            roundtrip(i, z, n);
            if (n == LIMIT) full = z;
            if (n == CUT) aligned = z;
        }
        memcpy(raw, rom[i] + extent[i] - 4096, 4096);
        size_t z = encode(i, 4096);
        CHECK(z < 128);
        roundtrip(i, z, 4096);
    }
    CHECK(ZSTD_freeCCtx(encoder) == 0 && ZSTD_sizeof_DCtx(decoder) == ZSTD_estimateDCtxSize());
    printf("libzstd %s  readonly_seg0=%d  ddict=%zu,%zu  dctx=%zu\n", ZSTD_versionString(),
           CAP, ZSTD_sizeof_DDict(dict[0]), ZSTD_sizeof_DDict(dict[1]), ZSTD_sizeof_DCtx(decoder));
    printf("bound(%d)=%zu  bound(%d)=%zu\n", LIMIT, ZSTD_compressBound(LIMIT), LIMIT+1, ZSTD_compressBound(LIMIT+1));
    printf("content noise decoded/stored  %d/%zu rejected  %d/%zu  %d/%zu\n", CAP, over, LIMIT, full, CUT, aligned);
    printf("raw+RLE decoded/stored %d/%d  short tails, padding, dictionary matches and rejection checks passed\n", CAP, CAP);
}
