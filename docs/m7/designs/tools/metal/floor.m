// macOS Apple Silicon. Build in this directory with
// xcrun clang -O2 -Wall -Wextra -Werror -fobjc-arc floor.m -framework Foundation -framework Metal -o /tmp/m7-floor
// /tmp/m7-floor > /tmp/floor.csv && cmp /tmp/floor.csv floor.csv
// CSV is emitted only after full image checks.
//
// One live texture set. Synthetic clears, lookup patterns and integer taps
// exercise resource separation, not SMAA, render quality or performance.
// allocatedSize and currentAllocatedSize are Metal allocation reports, not
// physical residency. The diagnostic readback buffer is outside the set.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

enum {
    Full, FullDepth, FullEdges, FullWeights,
    Floor, FloorDepth, FloorEdges, FloorWeights,
    Area, Search, Native0, Native1, Native2, Color4, Depth4, Count
};

enum { W = 1280, H = 590, ActiveW = 896, ActiveH = 413,
       ScratchH = 416, Row = W * 8, Page = 16384 };

typedef struct {
    const char *name, *formatName;
    MTLPixelFormat format;
    NSUInteger width, height, bytes;
    MTLTextureUsage usage;
} Spec;

#define READ MTLTextureUsageShaderRead
#define RT MTLTextureUsageRenderTarget
#define IMAGE(n, f, w, h, b, u) {n, #f, MTLPixelFormat##f, w, h, b, u}
#define BANK(n, w, h) \
    IMAGE(n "_color", RGBA16Float, w, h, 8, READ | RT), \
    IMAGE(n "_depth", Depth32Float, w, h, 4, RT), \
    IMAGE(n "_edges", RG8Unorm, w, h, 2, READ | RT), \
    IMAGE(n "_weights", RGBA8Unorm, w, h, 4, READ | RT)

static const Spec specs[] = {
    BANK("full", W, H),
    BANK("floor", ActiveW, ScratchH),
    IMAGE("area", RG8Unorm, 160, 560, 2, READ),
    IMAGE("search", R8Unorm, 64, 16, 1, READ),
    IMAGE("native_0", RGBA16Float, W, H, 8, READ | RT),
    IMAGE("native_1", RGBA16Float, W, H, 8, READ | RT),
    IMAGE("native_2", RGBA16Float, W, H, 8, READ | RT),
    IMAGE("msaa_color", RGBA16Float, W, H, 8, RT),
    IMAGE("msaa_depth", Depth32Float, W, H, 4, RT)
};
_Static_assert(sizeof specs / sizeof specs[0] == Count, "texture count");
typedef NSArray<id<MTLTexture>> *Textures;

static NSUInteger pages(NSUInteger n) {
    return (n + Page - 1) / Page;
}

static Textures allocate(id<MTLDevice> device) {
    NSMutableArray<id<MTLTexture>> *live = [NSMutableArray arrayWithCapacity:Count];
    for (NSUInteger i = 0; i < Count; ++i) {
        Spec s = specs[i];
        BOOL ms = i >= Color4;
        MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:s.format
            width:s.width height:s.height mipmapped:NO];
        d.usage = s.usage;
        d.storageMode = ms ? MTLStorageModeMemoryless : MTLStorageModePrivate;
        d.textureType = ms ? MTLTextureType2DMultisample : MTLTextureType2D;
        d.sampleCount = ms ? 4 : 1;
        id<MTLTexture> t = [device newTextureWithDescriptor:d];
        if (!t || t.device != device || t.storageMode != d.storageMode ||
            t.textureType != d.textureType || t.pixelFormat != s.format ||
            t.width != s.width || t.height != s.height || t.depth != 1 ||
            t.mipmapLevelCount != 1 || t.arrayLength != 1 ||
            t.sampleCount != d.sampleCount || t.usage != s.usage ||
            t.parentTexture || t.buffer || t.heap || t.isAliasable ||
            (!ms && t.allocatedSize < s.width*s.height*s.bytes)) {
            fprintf(stderr, "Unsupported texture or unexpected descriptor for %s\n", s.name);
            return nil;
        }
        for (id<MTLTexture> old in live) if (old == t) return nil;
        t.label = [NSString stringWithUTF8String:s.name];
        [live addObject:t];
    }
    return live;
}

// Two initialized lookup images, shared across both one-sample routes.
// Metal texture-to-buffer copies reuse the diagnostic buffer only after
// the initialization command and all three outputs have completed.
static BOOL upload(id<MTLCommandBuffer> cb, Textures live, id<MTLBuffer> buf) {
    id<MTLBlitCommandEncoder> copy = [cb blitCommandEncoder];
    if (!copy) return NO;
    NSUInteger start = 0;
    for (NSUInteger i = Area; i <= Search; ++i) {
        Spec s = specs[i];
        NSUInteger pitch = (s.width*s.bytes + 255) & ~255UL;
        if (start + pitch*s.height > buf.length) return NO;
        for (NSUInteger y = 0; y < s.height; ++y) {
            uint8_t *row = (uint8_t *)buf.contents + start + y*pitch;
            for (NSUInteger x = 0; x < s.width; ++x) {
                if (i == Area) {
                    row[2*x] = (x & 1) * 255;
                    row[2*x+1] = (y & 1) * 255;
                } else {
                    row[x] = ((x^y) & 1) * 255;
                }
            }
        }
        [copy copyFromBuffer:buf sourceOffset:start sourceBytesPerRow:pitch sourceBytesPerImage:pitch*s.height
            sourceSize:MTLSizeMake(s.width, s.height, 1) toTexture:live[i] destinationSlice:0
            destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
        start += pitch*s.height;
    }
    [copy endEncoding];
    return YES;
}

static id<MTLRenderPipelineState> tapPipeline(id<MTLDevice> device) {
    NSString *source = @"#include <metal_stdlib>\n"
        "using namespace metal;\n"
        "vertex float4 vs(uint i [[vertex_id]]) {\n"
        "  return float4(i==1 ? 3.0f : -1.0f, i==2 ? 3.0f : -1.0f, 0, 1);\n"
        "}\n"
        "fragment float4 taps(float4 p [[position]],\n"
        "  texture2d<float, access::read> color [[texture(0)]],\n"
        "  texture2d<float, access::read> edges [[texture(1)]],\n"
        "  texture2d<float, access::read> weights [[texture(2)]],\n"
        "  texture2d<float, access::read> area [[texture(3)]],\n"
        "  texture2d<float, access::read> search [[texture(4)]]) {\n"
        "  uint2 q = uint2(p.xy);\n"
        "  float2 a = area.read(q % uint2(160,560)).rg;\n"
        "  float s = search.read(q % uint2(64,16)).r;\n"
        "  return float4(color.read(q).r,edges.read(q).r+a.r,weights.read(q).b+s,a.g);\n"
        "}\n";
    NSError *error = nil;
    id<MTLLibrary> lib = [device newLibraryWithSource:source options:nil error:&error];
    if (!lib) {
        fprintf(stderr, "Diagnostic shader compilation failed: %s\n", error.description.UTF8String);
        return nil;
    }
    MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
    d.vertexFunction = [lib newFunctionWithName:@"vs"];
    d.fragmentFunction = [lib newFunctionWithName:@"taps"];
    d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA16Float;
    id<MTLRenderPipelineState> state = [device newRenderPipelineStateWithDescriptor:d error:&error];
    if (!state) fprintf(stderr, "Pipeline failed: %s\n", error.description.UTF8String);
    return state;
}

static void clear(MTLRenderPassColorAttachmentDescriptor *a, id<MTLTexture> t, MTLClearColor c) {
    a.texture = t;
    a.clearColor = c;
    a.loadAction = MTLLoadActionClear;
    a.storeAction = MTLStoreActionStore;
}

static BOOL produce(id<MTLCommandBuffer> cb, Textures live, id<MTLRenderPipelineState> taps,
                    NSUInteger base, NSUInteger dst) {
    BOOL ms = base == Color4, full = base == Full;
    MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
    p.depthAttachment.texture = live[base+1];
    p.depthAttachment.clearDepth = 0.5;
    p.depthAttachment.loadAction = MTLLoadActionClear;
    p.depthAttachment.storeAction = MTLStoreActionDontCare;
    if (ms) {
        clear(p.colorAttachments[0], live[base], MTLClearColorMake(1,0,1,1));
        p.colorAttachments[0].resolveTexture = live[dst];
        p.colorAttachments[0].storeAction = MTLStoreActionMultisampleResolve;
    } else {
        clear(p.colorAttachments[0], live[base], MTLClearColorMake(full ? 0.25 : 0.5,0,0,1));
        clear(p.colorAttachments[1], live[base+2], MTLClearColorMake(full,0,0,1));
        clear(p.colorAttachments[2], live[base+3], MTLClearColorMake(0,0,!full,1));
    }
    id<MTLRenderCommandEncoder> draw = [cb renderCommandEncoderWithDescriptor:p];
    if (!draw) return NO;
    [draw endEncoding];
    if (ms) return YES;

    MTLRenderPassDescriptor *output = [MTLRenderPassDescriptor renderPassDescriptor];
    clear(output.colorAttachments[0], live[dst], MTLClearColorMake(0,0,0,0));
    draw = [cb renderCommandEncoderWithDescriptor:output];
    if (!draw) return NO;
    [draw setRenderPipelineState:taps];
    // Preserve native backing, clear its unused border, and sample within
    // the active viewport. Three extra scissor rows must stay untouched.
    if (!full) {
        [draw setViewport:(MTLViewport){0, 0, ActiveW, ActiveH, 0, 1}];
        [draw setScissorRect:(MTLScissorRect){0, 0, ActiveW, ScratchH}];
    }
    [draw setFragmentTexture:live[base] atIndex:0];
    [draw setFragmentTexture:live[base+2] atIndex:1];
    [draw setFragmentTexture:live[base+3] atIndex:2];
    [draw setFragmentTexture:live[Area] atIndex:3];
    [draw setFragmentTexture:live[Search] atIndex:4];
    [draw drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [draw endEncoding];
    return YES;
}

static BOOL complete(id<MTLCommandBuffer> cb) {
    [cb commit];
    [cb waitUntilCompleted];
    if (cb.status == MTLCommandBufferStatusCompleted) return YES;
    fprintf(stderr, "Command failed: %s\n", cb.error.description.UTF8String);
    return NO;
}

static BOOL readback(id<MTLCommandQueue> queue, Textures live, id<MTLBuffer> buf, NSUInteger slot) {
    memset(buf.contents, 0xff, buf.length);
    id<MTLCommandBuffer> cb = [queue commandBuffer];
    id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
    if (!blit) return NO;
    [blit copyFromTexture:live[slot] sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0,0,0)
        sourceSize:MTLSizeMake(W,H,1) toBuffer:buf destinationOffset:0
        destinationBytesPerRow:Row destinationBytesPerImage:Row*H];
    [blit endEncoding];
    if (!complete(cb)) return NO;
    const uint16_t *pixels = buf.contents;
    const uint16_t code[] = {0, 0x3c00, 0x4000}; // 0, 1 and 2 in binary16
    for (NSUInteger y = 0; y < H; ++y) {
        for (NSUInteger x = 0; x < W; ++x) {
            uint16_t want[] = {0x3c00, 0, 0x3c00, 0x3c00};
            if (slot == Native2 && (x >= ActiveW || y >= ActiveH)) {
                memset(want, 0, sizeof want);
            } else if (slot != Native1) {
                want[0] = slot == Native0 ? 0x3400 : 0x3800; // 1/4 or 1/2
                want[1] = code[(slot == Native0)+(x & 1)];
                want[2] = code[(slot == Native2)+((x^y) & 1)];
                want[3] = code[y & 1];
            }
            if (memcmp(pixels + 4*(y*W+x), want, sizeof want)) {
                fprintf(stderr, "Mismatch on %s at %lu,%lu\n", specs[slot].name, x, y);
                return NO;
            }
        }
    }
    return YES;
}

int main(void) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device || ![device supportsFamily:MTLGPUFamilyApple7] ||
            ![device supportsTextureSampleCount:4] || !device.hasUnifiedMemory) {
            fprintf(stderr, "Requires an Apple7 or later unified Metal device with 4x MSAA.\n");
            return 2;
        }
        NSUInteger before = device.currentAllocatedSize;
        Textures live = allocate(device);
        if (!live) return 1;
        NSUInteger after = device.currentAllocatedSize;
        NSUInteger total = 0, rounded = 0;
        for (id<MTLTexture> t in live) {
            total += t.allocatedSize;
            rounded += pages(t.allocatedSize);
        }
        fprintf(stderr, "%s: retained %lu B, %lu pages. Device allocation before/after %lu/%lu B.\n",
                device.name.UTF8String, total, rounded, before, after);
        id<MTLCommandQueue> q = [device newCommandQueue];
        id<MTLRenderPipelineState> taps = tapPipeline(device);
        id<MTLBuffer> diag = [device newBufferWithLength:Row*H options:MTLResourceStorageModeShared];
        if (!q || !taps || !diag || !diag.contents || diag.length != Row*H) return 1;
        id<MTLCommandBuffer> cb = [q commandBuffer];
        if (!cb || !upload(cb, live, diag) ||
            !produce(cb, live, taps, Full, Native0) ||
            !produce(cb, live, taps, Color4, Native1) ||
            !produce(cb, live, taps, Floor, Native2) || !complete(cb)) return 1;
        for (NSUInteger i = Native0; i <= Native2; ++i) {
            if (!readback(q, live, diag, i)) return 1;
        }
        fprintf(stderr, "Matched %d binary16 components. Diagnostic buffer %lu B allocated.\n",
                3*W*H*4, diag.allocatedSize);
        puts("name,format,width,height,usage,storage,samples,mips,logical_bytes,allocated_bytes,pages16k,device");
        for (NSUInteger i = 0; i < Count; ++i) {
            id<MTLTexture> t = live[i];
            Spec s = specs[i];
            const char *usage = s.usage == READ ? "ShaderRead" :
                                s.usage == RT ? "RenderTarget" : "ShaderRead|RenderTarget";
            printf("%s,%s,%lu,%lu,%s,%s,%lu,%lu,%lu,%lu,%lu,%s\n",
                   s.name, s.formatName, s.width, s.height, usage,
                   i >= Color4 ? "Memoryless" : "Private", t.sampleCount, t.mipmapLevelCount,
                   s.width*s.height*s.bytes*t.sampleCount, t.allocatedSize, pages(t.allocatedSize),
                   device.name.UTF8String);
        }
        return fflush(stdout) == 0 && !ferror(stdout) ? 0 : 1;
    }
}
