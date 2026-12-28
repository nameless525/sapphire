// macOS, Apple Silicon. Build with xcrun clang -O2 -fobjc-arc layouts.m
// -framework Foundation -framework Metal -o layouts
//
// Probe one standalone resource at a time. No heap allocation, command queue,
// upload or rendering. Neither size column measures physical residency.
// Texture capabilities: https://developer.apple.com/metal/Metal-Feature-Set-Tables.pdf
#include "descriptors.h"

static NSUInteger logicalBytes(Texture t) {
    NSUInteger block = 1, bytes;
    switch (t.format) {
        case MTLPixelFormatR8Snorm:
        case MTLPixelFormatR8Unorm: bytes = 1; break;
        case MTLPixelFormatRG8Unorm:
        case MTLPixelFormatR16Uint:
        case MTLPixelFormatR16Float:
        case MTLPixelFormatDepth16Unorm: bytes = 2; break;
        case MTLPixelFormatRGB10A2Unorm:
        case MTLPixelFormatRGB9E5Float:
        case MTLPixelFormatRGBA8Snorm:
        case MTLPixelFormatRGBA8Unorm_sRGB:
        case MTLPixelFormatRGBA8Unorm:
        case MTLPixelFormatRGBA8Uint:
        case MTLPixelFormatRG11B10Float:
        case MTLPixelFormatR32Uint:
        case MTLPixelFormatDepth32Float: bytes = 4; break;
        case MTLPixelFormatDepth32Float_Stencil8: bytes = 5; break; // component bits only
        case MTLPixelFormatRGBA16Float:
        case MTLPixelFormatRG32Uint: bytes = 8; break;
        case MTLPixelFormatASTC_6x6_sRGB: block = 6; bytes = 16; break;
        case MTLPixelFormatASTC_8x8_LDR: block = 8; bytes = 16; break;
        default: return 0;
    }
    NSUInteger total = 0;
    for (NSUInteger i = 0; i < t.mips; ++i) {
        NSUInteger w = MAX(1UL, t.width >> i), h = MAX(1UL, t.height >> i);
        NSUInteger d = MAX(1UL, t.depth >> i);
        total += ((w + block - 1) / block) * ((h + block - 1) / block) * d * bytes;
    }
    NSUInteger faces = t.type == MTLTextureTypeCubeArray ? 6 : 1;
    return total * t.arrayLength * faces * t.samples;
}

static BOOL probeTexture(id<MTLDevice> device, Texture t) {
    NSUInteger logical = logicalBytes(t);
    if (!logical || logical > 40UL * 1024 * 1024) return NO;
    MTLTextureDescriptor *desc = textureDescriptor(t);

    // A memoryless attachment has no heap placement. Reserve the pair
    // (0,0) for this case and still report allocatedSize from Metal.
    MTLSizeAndAlign heap = {0, 0};
    if (t.storage == MTLStorageModePrivate) {
        heap = [device heapTextureSizeAndAlignWithDescriptor:desc];
    }
    id<MTLTexture> tex = [device newTextureWithDescriptor:desc];
    BOOL match = matchesTexture(tex, t);
    const char *usage = t.usage == Read ? "ShaderRead" :
                        t.usage == Target ? "RenderTarget" : "ShaderRead|RenderTarget";
    printf("%s,%s,%s,%lu,%lu,%lu,%lu,%lu,%lu,%s,%s,%lu,%d,%lu,%lu,%lu\n",
           t.name, t.typeName, t.formatName, t.width, t.height, t.depth,
           t.arrayLength, t.mips, t.samples, usage,
           t.storage == MTLStorageModePrivate ? "Private" : "Memoryless",
           logical, match, tex.allocatedSize, heap.size, heap.align);
    return match;
}

static BOOL probeBuffer(id<MTLDevice> device) {
    const NSUInteger length = 160 * 1024;
    MTLResourceOptions opts = MTLResourceStorageModePrivate;
    MTLSizeAndAlign heap = [device heapBufferSizeAndAlignWithLength:length options:opts];
    id<MTLBuffer> buf = [device newBufferWithLength:length options:opts];
    BOOL match = buf && buf.length == length && buf.storageMode == MTLStorageModePrivate;
    // For a buffer the width is its length in bytes. There is no texture usage.
    printf("crhi_buffer,Buffer,None,%lu,1,1,1,1,1,None,Private,%lu,%d,%lu,%lu,%lu\n",
           length, length, match, buf.allocatedSize, heap.size, heap.align);
    return match;
}

int main(void) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device || ![device supportsFamily:MTLGPUFamilyApple7] ||
            ![device supportsTextureSampleCount:4]) {
            fprintf(stderr, "Requires an Apple7 or later Metal device with 4x MSAA.\n");
            return 2;
        }
        puts("id,type,format,width,height,depth,array_length,mips,samples,usage,storage,"
             "logical_bytes,success,allocated_bytes,heap_size,heap_align");
        BOOL ok = YES;
        for (size_t i = 0; i < sizeof textures / sizeof textures[0]; ++i) {
            @autoreleasepool {
                if (!probeTexture(device, textures[i])) ok = NO;
            }
        }
        @autoreleasepool {
            if (!probeBuffer(device)) ok = NO;
        }
        return ok && fflush(stdout) == 0 && !ferror(stdout) ? 0 : 1;
    }
}
