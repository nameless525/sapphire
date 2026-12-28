#pragma once
// Shared native survey and placement descriptors.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdio.h>

typedef struct {
    const char *name, *typeName, *formatName;
    MTLTextureType type;
    MTLPixelFormat format;
    NSUInteger width, height, depth, arrayLength, mips, samples;
    MTLTextureUsage usage;
    MTLStorageMode storage;
} Texture;

// Keep enum values and CSV names together. Blit copies need no extra Metal
// texture usage bit. All views assumed to preserve the parent pixel format.
#define TEX(name, type, format, w, h, d, n, m, s, usage, storage) \
    {name, #type, #format, MTLTextureType##type, MTLPixelFormat##format, \
     w, h, d, n, m, s, usage, MTLStorageMode##storage}
#define PLANE(name, format, w, h, m, usage) \
    TEX(name, 2D, format, w, h, 1, 1, m, 1, usage, Private)
#define VOLUME(name, format, w, h, d) \
    TEX(name, 3D, format, w, h, d, 1, 1, 1, Read, Private)
#define MSAA(name, format, storage) \
    TEX(name, 2DMultisample, format, 1280, 590, 1, 1, 1, 4, Target, storage)
#define BLOOM(prefix, format) \
    PLANE(prefix "_chain", format, 640, 295, 4, Both), \
    PLANE(prefix "_m0",    format, 640, 295, 1, Both), \
    PLANE(prefix "_m1",    format, 320, 147, 1, Both), \
    PLANE(prefix "_m2",    format, 160,  73, 1, Both), \
    PLANE(prefix "_m3",    format,  80,  36, 1, Both), \
    PLANE(prefix "_ceil1", format, 320, 148, 1, Both), \
    PLANE(prefix "_ceil2", format, 160,  74, 1, Both), \
    PLANE(prefix "_ceil3", format,  80,  37, 1, Both)

static const MTLTextureUsage Read = MTLTextureUsageShaderRead;
static const MTLTextureUsage Target = MTLTextureUsageRenderTarget;
static const MTLTextureUsage Both = Read | Target;

static const Texture textures[] = {
    // D38 §4 and D39 §9.2. The 43-page candidate also needs the device
    // buffer below and a separate 48 KiB host arena outside this probe.
    PLANE("cr3_vat", RGB10A2Unorm, 128, 48, 1, Read),
    PLANE("cr3_bmt", RG32Uint, 32, 96, 1, Read),
    VOLUME("gi1_packed_rgb", RGB9E5Float, 64, 12, 4),
    VOLUME("gi1_packed_dir", RGBA8Snorm, 64, 12, 4),
    TEX("rf1_cube", CubeArray, RGB9E5Float, 32, 32, 1, 4, 6, 1, Read, Private),
    PLANE("rf1_r11", RG11B10Float, 32, 32, 1, Both),
    PLANE("rf1_depth", Depth16Unorm, 32, 32, 1, Target),
    PLANE("rf1_pack", R32Uint, 32, 32, 1, Target),
    // Assume quantized heights decoded with per-cell minimum and scale.
    PLANE("hi5_l3", R16Uint, 128, 128, 1, Read),
    PLANE("hi5_l4", R16Uint, 128, 128, 1, Read),
    TEX("hi57_astc", 2DArray, ASTC_8x8_LDR, 256, 256, 1, 4, 2, 1, Read, Private),
    PLANE("hi8_snow", R8Unorm, 256, 256, 1, Both),

    // Alternative descriptors. The linear 256 B copy pitch for 16-wide
    // volumes belongs to staging, never to the tight payload or heap query.
    VOLUME("gi1_native_rgb", RGB9E5Float, 16, 12, 16),
    VOLUME("gi1_native_dir", RGBA8Snorm, 16, 12, 16),
    VOLUME("gi1_trans_rgb", RGB9E5Float, 12, 16, 16),
    VOLUME("gi1_trans_dir", RGBA8Snorm, 12, 16, 16),
    VOLUME("gi1_padded_rgb", RGB9E5Float, 64, 8, 8),
    VOLUME("gi1_padded_dir", RGBA8Snorm, 64, 8, 8),
    // Atlas permutations keep the same probe count and format.
    VOLUME("gi1_dh_y_rgb", RGB9E5Float, 32, 36, 32),
    VOLUME("gi1_dh_y_dir", RGBA8Snorm, 32, 36, 32),
    VOLUME("gi1_dh_z_rgb", RGB9E5Float, 32, 32, 36),
    VOLUME("gi1_dh_z_dir", RGBA8Snorm, 32, 32, 36),
    VOLUME("gi1_dh_slab_rgb", RGB9E5Float, 32, 12, 96),
    VOLUME("gi1_dh_slab_dir", RGBA8Snorm, 32, 12, 96),
    TEX("rf1_bank32", 2DArray, RGB9E5Float, 32, 8, 1, 128, 1, 1, Read, Private),
    // RF1 pressure control. Clear the entire padded attachment. Only 32²
    // texels carry color and the pack pass never reads its own destination.
    PLANE("rf1_strip_r11", RG11B10Float, 33, 33, 1, Both),
    PLANE("rf1_strip_rgba16", RGBA16Float, 32, 33, 1, Both),
    TEX("rf1_strip_depth33", 2D, Depth16Unorm, 33, 33, 1, 1, 1, 1, Target, Memoryless),
    TEX("rf1_strip_depth32", 2D, Depth16Unorm, 32, 33, 1, 1, 1, 1, Target, Memoryless),
    PLANE("rf1_strip_pack", R32Uint, 175, 9, 1, Target),
    PLANE("rf1_packed", RGB9E5Float, 256, 128, 1, Read),
    TEX("rf1_array", 2DArray, RGB9E5Float, 32, 32, 1, 24, 6, 1, Read, Private),
    PLANE("rf1_rgba16", RGBA16Float, 32, 32, 1, Both),
    PLANE("hi5_float", R16Float, 128, 128, 1, Read),
    TEX("hi57_rgba8", 2DArray, RGBA8Unorm, 256, 256, 1, 4, 2, 1, Read, Private),
    TEX("hi57_trial", 2DArray, RGBA8Unorm, 64, 64, 1, 4, 2, 1, Read, Private),
    PLANE("hi5_astc", ASTC_8x8_LDR, 256, 256, 2, Read),
    PLANE("hi7_astc", ASTC_8x8_LDR, 256, 512, 2, Read),

    // D12, D17 and D39. Discardable 4x attachments and persistent 1x
    // resolves. Memoryless comparison only for the attachment-only cases.
    MSAA("ml_rgba16_msaa", RGBA16Float, Private),
    MSAA("ml_r11_msaa", RG11B10Float, Private),
    MSAA("ml_depth_msaa", Depth32Float, Private),
    MSAA("ml_rgba16_tile", RGBA16Float, Memoryless),
    MSAA("ml_r11_tile", RG11B10Float, Memoryless),
    MSAA("ml_depth_tile", Depth32Float, Memoryless),
    PLANE("ml_rgba16_resolve", RGBA16Float, 1280, 590, 1, Both),
    PLANE("ml_r11_resolve", RG11B10Float, 1280, 590, 1, Both),
    PLANE("ml_depth", Depth32Float, 1280, 590, 1, Target),
    PLANE("ml_portal_depth", Depth32Float, 640, 295, 1, Target),
    PLANE("ml_soft_depth", Depth16Unorm, 640, 295, 1, Target),
    // Desktop F4 with a sampled winner, optional stencil control or
    // separate freshly cleared attachment for canonical replay.
    PLANE("dh_depth", Depth32Float, 2560, 1440, 1, Both),
    PLANE("dh_tie_depth", Depth32Float_Stencil8, 2560, 1440, 1, Both),
    PLANE("dh_replay_depth", Depth32Float, 2560, 1440, 1, Target),
    BLOOM("bloom_r11", RG11B10Float),
    BLOOM("bloom_rgba16", RGBA16Float),

    // D9 §1.1 and D14/D15 atlas, bake and clipmap controls.
    VOLUME("l31_desktop", R8Snorm, 256, 96, 32),
    VOLUME("l31_mh", R8Snorm, 256, 64, 32),
    PLANE("wl1b_single", ASTC_6x6_sRGB, 240, 240, 8, Read),
    TEX("wl1b_base", 2DArray, ASTC_6x6_sRGB, 240, 240, 1, 4, 1, 1, Read, Private),
    TEX("wl1b_mh", 2DArray, ASTC_6x6_sRGB, 1008, 1008, 1, 4, 10, 1, Read, Private),
    TEX("wl1b_astc", 2DArray, ASTC_6x6_sRGB, 240, 240, 1, 4, 8, 1, Read, Private),
    TEX("wl1b_rgba8", 2DArray, RGBA8Unorm_sRGB, 240, 240, 1, 4, 8, 1, Read, Private),
    TEX("wl1b_trial_base", 2DArray, RGBA8Unorm_sRGB, 80, 80, 1, 4, 1, 1, Read, Private),
    TEX("wl1b_trial", 2DArray, RGBA8Unorm_sRGB, 80, 80, 1, 4, 7, 1, Read, Private),
    PLANE("ui_pages", R8Unorm, 1024, 512, 1, Read),
    TEX("ui_pages_array", 2DArray, R8Unorm, 512, 512, 1, 2, 1, 1, Read, Private),
    VOLUME("ui_pages_xz", R8Unorm, 1024, 1, 512),
    PLANE("ui_desktop", R8Unorm, 1024, 1024, 1, Read),
    VOLUME("ui_desktop_xz", R8Unorm, 1024, 1, 1024),
    PLANE("ui_map", RG8Unorm, 256, 256, 1, Read),
    PLANE("ui_fog", R8Unorm, 128, 128, 1, Read),
    PLANE("ui_map_pairs", RGBA8Unorm, 4096, 8, 1, Read),
    PLANE("ui_fog_strip", R8Unorm, 2048, 8, 1, Read),
    PLANE("ui_map_strip16", RG8Unorm, 4096, 16, 1, Read),
    PLANE("ui_fog_strip16", R8Unorm, 1024, 16, 1, Read),
    PLANE("bi3_astc", ASTC_6x6_sRGB, 576, 576, 10, Read),
    PLANE("bi3_trial", RGBA8Unorm_sRGB, 192, 192, 8, Read),
    PLANE("bi3_rgba8", RGBA8Unorm_sRGB, 576, 576, 10, Read),
    PLANE("bi4_l0", RGBA8Unorm, 256, 256, 2, Both),
    PLANE("bi4_l1", RGBA8Unorm, 256, 256, 2, Both),
    PLANE("bi4_l2", RGBA8Unorm, 128, 128, 2, Both),
    PLANE("bi4_normal", RG8Unorm, 256, 256, 2, Both),
    PLANE("bi4_ids", RGBA8Uint, 128, 128, 1, Read),
    PLANE("bi4_weights", RGBA8Unorm, 128, 128, 1, Read),
    PLANE("wl8_color", RGBA8Unorm, 256, 256, 1, Both),
    PLANE("wl8_height", R16Float, 256, 256, 1, Both),

    // WL1: same 32 bones x 240 frames, 16 frames per row in the strip.
    PLANE("wl1_bmt", RG32Uint, 32, 240, 1, Read),
    PLANE("wl1_bmt_strip", RG32Uint, 512, 15, 1, Read),
    // WL1b ML: 2x2 phases vs 24x11 cells in a single base level.
    PLANE("wl1b_square", ASTC_6x6_sRGB, 480, 480, 1, Read),
    PLANE("wl1b_trial_square", RGBA8Unorm_sRGB, 160, 160, 1, Read),
    PLANE("wl1b_rect", ASTC_6x6_sRGB, 720, 330, 1, Read),
    PLANE("wl1b_trial_rect", RGBA8Unorm_sRGB, 240, 110, 1, Read),
    // WL1b MH: four 1008 bases, then two separately authored 3-level trials.
    TEX("wl1b_mh_base", 2DArray, ASTC_6x6_sRGB, 1008, 1008, 1, 4, 1, 1, Read, Private),
    PLANE("wl1b_mh_square", ASTC_6x6_sRGB, 2016, 2016, 1, Read),
    PLANE("wl1b_mh_rect", ASTC_6x6_sRGB, 3024, 1386, 1, Read),
    PLANE("wl1b_mh_three", ASTC_6x6_sRGB, 1536, 1536, 3, Read),
    PLANE("wl1b_mh_trial_three", RGBA8Unorm_sRGB, 512, 512, 3, Read),
    // BI3: native levels 0..2 and the same cells in three horizontal bands.
    PLANE("bi3_astc_three", ASTC_6x6_sRGB, 576, 576, 3, Read),
    PLANE("bi3_trial_three", RGBA8Unorm_sRGB, 192, 192, 3, Read),
    PLANE("bi3_pack", ASTC_6x6_sRGB, 576, 756, 1, Read),
    PLANE("bi3_trial_pack", RGBA8Unorm_sRGB, 192, 252, 1, Read),
    // BI4: same samples, narrower reusable source window.
    PLANE("bi4_ids_narrow", RGBA8Uint, 64, 128, 1, Read),
    PLANE("bi4_weights_narrow", RGBA8Unorm, 64, 128, 1, Read),
    // BI4: 130x58 logical source windows in row-major strips.
    PLANE("bi4_ids_strip", RGBA8Uint, 512, 15, 1, Read),
    PLANE("bi4_weights_strip", RGBA8Unorm, 512, 15, 1, Read),
    // Alternative CR3 VAT columns, two BMT banks, HI5 heights and a
    // shared HI5 + HI7 tail layer. All original texels remain present.
    TEX("cr3_vat_slice", 2DArray, RGB10A2Unorm, 8, 48, 1, 16, 1, 1, Read, Private),
    TEX("cr3_bmt_head", 2DArray, RG32Uint, 32, 8, 1, 8, 1, 1, Read, Private),
    TEX("cr3_bmt_tail", 2DArray, RG32Uint, 32, 8, 1, 4, 1, 1, Read, Private),
    TEX("hi5_heights", 2DArray, R16Uint, 128, 8, 1, 32, 1, 1, Read, Private),
    TEX("hi57_mip5", 2DArray, ASTC_8x8_LDR, 256, 256, 1, 5, 1, 1, Read, Private),
    PLANE("hi57_square", ASTC_8x8_LDR, 512, 512, 2, Read),
    TEX("cr3_bmt_slice", 2DArray, RG32Uint, 32, 8, 1, 12, 1, 1, Read, Private),
    PLANE("hi57_square_trial", RGBA8Unorm, 128, 128, 2, Read),
    TEX("hi57_trial5", 2DArray, RGBA8Unorm, 64, 64, 1, 5, 1, 1, Read, Private),
    TEX("cr3_shared", 2DArray, RGB10A2Unorm, 64, 8, 1, 24, 1, 1, Read, Private),
    TEX("hi57_trial8", 2DArray, RGBA8Unorm, 64, 8, 1, 40, 1, 1, Read, Private),

    // Distinct auxiliaries in the ML placement test. The shadow and P03
    // depth descriptors are per surface. Do not bill a main target twice.
    PLANE("ml_p03", R32Uint, 1280, 590, 1, Both),
    PLANE("ml_trans", R8Unorm, 640, 295, 1, Both),
    PLANE("ml_near", R16Float, 640, 295, 1, Both),
    VOLUME("ml_lut", RGBA8Unorm, 16, 16, 16),
    PLANE("ml_shadow", Depth16Unorm, 704, 704, 1, Both),
    PLANE("mh_static", Depth16Unorm, 1024, 320, 1, Both),
    PLANE("mh_dynamic", Depth16Unorm, 1024, 1392, 1, Both),
    PLANE("dl_static", Depth16Unorm, 1024, 3072, 1, Both),
    PLANE("dl_dynamic", Depth16Unorm, 2048, 2048, 1, Both),
    PLANE("dh_static", Depth16Unorm, 2048, 4096, 1, Both),
    PLANE("dh_dynamic", Depth16Unorm, 4096, 5120, 1, Both),

    // WL4b: static and dynamic in physical page grids of 16x28 and
    // 32x40 DH, 16x32 and 32x32 DL, 32x10 and 32x42 MH, 8x12 and 8x16 ML.
    PLANE("dh_static_compact", Depth16Unorm, 2048, 3584, 1, Both),
    PLANE("dl_static_compact", Depth16Unorm, 1024, 2048, 1, Both),
    PLANE("mh_dynamic_compact", Depth16Unorm, 1024, 1344, 1, Both),
    PLANE("ml_static_compact", Depth16Unorm, 512, 768, 1, Both),
    PLANE("ml_dynamic_compact", Depth16Unorm, 512, 1024, 1, Both),

    // Same 24 or 16 independent 32^3 bricks, different physical axes.
    VOLUME("l31_desktop_z", R8Snorm, 256, 32, 96),
    VOLUME("l31_desktop_box", R8Snorm, 128, 64, 96),
    VOLUME("l31_mh_z", R8Snorm, 256, 32, 64),
    VOLUME("l31_mh_box", R8Snorm, 128, 64, 64),

    // D39 §9.2, the 42-page ML set. GI1 v4 holds two cascades of 16x8x16
    // probes in one volume a plane. The next four rows are rejected layouts.
    VOLUME("gi1_v4_rgb", RGB9E5Float, 16, 8, 32),
    VOLUME("gi1_v4_dir", RGBA8Snorm, 16, 8, 32),
    VOLUME("gi1_v4_cube_rgb", RGB9E5Float, 16, 16, 16),
    VOLUME("gi1_v4_cube_dir", RGBA8Snorm, 16, 16, 16),
    VOLUME("gi1_v4_wide_rgb", RGB9E5Float, 64, 16, 4),
    VOLUME("gi1_v4_wide_dir", RGBA8Snorm, 64, 16, 4),
    // RF1 v2.1: four octahedral maps as quadrants or as layers, all six
    // captured faces until the pack, and the target of its two passes.
    PLANE("rf1_oct", RGB9E5Float, 128, 128, 5, Read),
    TEX("rf1_oct_array", 2DArray, RGB9E5Float, 64, 64, 1, 4, 5, 1, Read, Private),
    TEX("rf1_capture6", 2DArray, RGBA16Float, 32, 32, 1, 6, 1, 1, Both, Private),
    PLANE("rf1_oct_pack", R32Uint, 512, 8, 1, Target),
    // HI8 snow as strips, and the plain texture without RenderTarget.
    TEX("hi8_snow_strips", 2DArray, R8Unorm, 256, 8, 1, 32, 1, 1, Read, Private),
    PLANE("hi8_snow_read", R8Unorm, 256, 256, 1, Read),
};

static MTLTextureDescriptor *textureDescriptor(Texture t) {
    MTLTextureDescriptor *desc = [MTLTextureDescriptor new];
    desc.textureType = t.type;
    desc.pixelFormat = t.format;
    desc.width = t.width;
    desc.height = t.height;
    desc.depth = t.depth;
    desc.arrayLength = t.arrayLength;
    desc.mipmapLevelCount = t.mips;
    desc.sampleCount = t.samples;
    desc.usage = t.usage;
    desc.storageMode = t.storage;
    return desc;
}

static BOOL matchesTexture(id<MTLTexture> tex, Texture t) {
    return tex && tex.textureType == t.type && tex.pixelFormat == t.format &&
        tex.width == t.width && tex.height == t.height && tex.depth == t.depth &&
        tex.arrayLength == t.arrayLength && tex.mipmapLevelCount == t.mips &&
        tex.sampleCount == t.samples && tex.storageMode == t.storage && tex.usage == t.usage;
}
