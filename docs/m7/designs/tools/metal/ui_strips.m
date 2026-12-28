// D19 Metal diagnostic only. See test_m7_ui_strips.py for the exact input.
// xcrun clang -O2 -fobjc-arc -framework Foundation -framework Metal ui_strips.m -o ui_strips
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

enum { SCREEN = 995840, ATLAS = 524288, UNIFORMS = 908544, RECORDS = UNIFORMS + 3*10496,
       W = 64*24, H = 32*24, OUTPUT = W*H*4, EXPECT = 2035*24*24*4 };

static NSString *const source =
@"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct Out { float4 p [[position]]; uint a [[flat]]; };\n"
"vertex Out vs(uint v [[vertex_id]], uint i [[instance_id]],\n"
"              device const uint *records [[buffer(0)]], constant uint& base [[buffer(1)]]) {\n"
"    constexpr uint2 corner[] = {{0,0},{1,0},{0,1},{0,1},{1,0},{1,1}};\n"
"    i += base;\n"
"    uint cell = i < 201 ? 3000 : (i < 236 ? 2000 + i-201 : i-236);\n"
"    float2 xy = float2(uint2(cell%64,cell/64)+corner[v]);\n"
"    return {float4(xy/float2(32,-16)+float2(-1,1),0,1), records[i*6+3]};\n"
"}\n"
"uint byte_at(texture3d<float,access::read> atlas, uint a, uint b, uint y) {\n"
"    uint tag = a >> 30, u, z;\n"
"    if (tag == 3) {\n"
"        // Tag 11: folded pins in the reserved SDF gutter (two rows per Z slice).\n"
"        u = (a & 65535u) + 12u * (y & 1u) + b;\n"
"        z = ((a >> 16) & 16383u) + (y >> 1);\n"
"    } else if (tag == 2) {\n"
"        // Tag 10: vertical pins in Zone A (direct (x, z) origin, one row per Z slice).\n"
"        u = (a & 65535u) + b;\n"
"        z = ((a >> 16) & 16383u) + y;\n"
"    } else {\n"
"        // Tag 00 (linear) or Tag 01 (two strips) in Zone B / C2 / A_overflow.\n"
"        uint i = (a & 0x3fffffffu) + 12u * y + b;\n"
"        if (tag == 1) {\n"
"            uint w = min((a >> 26) & 15u, 12u);\n"
"            i = b < w ? (a & 8191u) * 24u + y * w + b\n"
"                      : ((a >> 13) & 8191u) * 24u + y * (12u - w) + (b - w);\n"
"        }\n"
"        if (i < 131072u) {\n"
"            u = 512u + (i & 511u);\n"
"            z = i >> 9;\n"
"        } else if (i < 196608u) {\n"
"            u = 768u + (i & 255u);\n"
"            z = 256u + ((i - 131072u) >> 8);\n"
"        } else {\n"
"            // 3rd branch: disjoint Zone A overflow [0, 512) x [372, 500) (65,536 B).\n"
"            uint ov = i - 196608u;\n"
"            u = ov & 511u;\n"
"            z = 372u + (ov >> 9);\n"
"        }\n"
"    }\n"
"    uint3 safe = uint3(min(u, atlas.get_width() - 1u), 0u, min(z, atlas.get_depth() - 1u));\n"
"    return uint(round(atlas.read(safe).r * 255.0f));\n"
"}\n"
"uint2 tap_pair(texture3d<float,access::read> atlas, uint a, uint x0, uint x1, uint y) {\n"
"    uint b0 = x0 >> 1, b1 = x1 >> 1;\n"
"    uint v0 = byte_at(atlas, a, b0, y);\n"
"    uint n0 = (v0 >> ((x0 & 1u) * 4u)) & 15u;\n"
"    if (b0 == b1) {\n"
"        return uint2(n0, (v0 >> ((x1 & 1u) * 4u)) & 15u);\n"
"    }\n"
"    uint v1 = byte_at(atlas, a, b1, y);\n"
"    return uint2(n0, (v1 >> ((x1 & 1u) * 4u)) & 15u);\n"
"}\n"
"fragment uint4 fs(Out in [[stage_in]], texture3d<float,access::read> atlas [[texture(0)]]) {\n"
"    uint x = uint(in.p.x)%24, y = uint(in.p.y)%24, a = in.a;\n"
"    uint r = min(23u,x+1), b = min(23u,y+1);\n"
"    uint2 top = tap_pair(atlas, a, x, r, y);\n"
"    if (y == b) return uint4(top.x, top.y, top.x, top.y);\n"
"    uint2 bot = tap_pair(atlas, a, x, r, b);\n"
"    return uint4(top.x, top.y, bot.x, bot.y);\n"
"}\n";

static void upload(id<MTLCommandBuffer> cb, id<MTLTexture> atlas, id<MTLBuffer> src, int run) {
    id<MTLBlitCommandEncoder> blit = cb.blitCommandEncoder;
    NSUInteger start = run ? (run == 1 ? ATLAS : ATLAS+192256) : 0;
    NSUInteger rows = run == 1 ? 238 : 237;
    for (int rect=0; rect<(run ? 3 : 1); ++rect) {
        NSUInteger pitch = !run ? 1024 : rect == 0 ? 512 : 256;
        NSUInteger width = rect == 2 ? (run == 1 ? 96 : 64) : pitch;
        NSUInteger depth = !run ? 512 : rect == 0 ? 256 : rect == 1 ? rows : 1;
        NSUInteger x = !run ? 0 : rect == 0 ? 512 : 768;
        NSUInteger z = rect == 0 ? 0 : rect == 1 ? 256 : 256+rows;
        [blit copyFromBuffer:src sourceOffset:start sourceBytesPerRow:pitch
         sourceBytesPerImage:pitch sourceSize:MTLSizeMake(width,1,depth)
         toTexture:atlas destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(x,0,z)];
        start += pitch*depth;
    }
    [blit endEncoding];
}

static BOOL draw(id<MTLCommandQueue> queue, id<MTLRenderPipelineState> pipeline,
                 const uint8_t *data, BOOL compact, const uint8_t *expected, NSMutableData *last) {
    id<MTLDevice> gpu = queue.device;
    id<MTLBuffer> src = [gpu newBufferWithBytes:data length:SCREEN options:MTLResourceStorageModeShared];
    id<MTLBuffer> out = [gpu newBufferWithLength:OUTPUT+ATLAS options:MTLResourceStorageModeShared];
    MTLTextureDescriptor *t = [MTLTextureDescriptor new];
    t.textureType = MTLTextureType3D;
    t.pixelFormat = MTLPixelFormatR8Unorm;
    t.width = 1024; t.height = 1; t.depth = 512;
    t.usage = MTLTextureUsageShaderRead;
    t.storageMode = MTLStorageModePrivate;
    id<MTLTexture> atlas = [gpu newTextureWithDescriptor:t];
    MTLTextureDescriptor *o = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint
                                 width:W height:H mipmapped:NO];
    o.usage = MTLTextureUsageRenderTarget;
    o.storageMode = MTLStorageModePrivate;
    id<MTLTexture> target = [gpu newTextureWithDescriptor:o];
    id<MTLCommandBuffer> cb = queue.commandBuffer;
    if (!src || !out || !atlas || !target || !cb || atlas.allocatedSize != ATLAS) return NO;
    NSUInteger counts[] = {903,667,666};
    for (int pass=0; pass<(compact ? 1 : 3); ++pass) {
        upload(cb,atlas,src,pass);
        MTLRenderPassDescriptor *desc = [MTLRenderPassDescriptor renderPassDescriptor];
        desc.colorAttachments[0].texture = target;
        desc.colorAttachments[0].loadAction = pass ? MTLLoadActionLoad : MTLLoadActionClear;
        desc.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:desc];
        [enc setRenderPipelineState:pipeline];
        [enc setFragmentTexture:atlas atIndex:0];
        [enc setVertexBuffer:src offset:RECORDS atIndex:0];
        for (int page=pass; page<(compact ? 3 : pass+1); ++page) {
            [enc setVertexBuffer:src offset:UNIFORMS+10496*page atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:counts[page]];
        }
        [enc endEncoding];
    }
    if (compact) upload(cb,atlas,src,1);
    id<MTLBlitCommandEncoder> read = cb.blitCommandEncoder;
    [read copyFromTexture:target sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0,0,0)
          sourceSize:MTLSizeMake(W,H,1) toBuffer:out destinationOffset:0
          destinationBytesPerRow:W*4 destinationBytesPerImage:OUTPUT];
    [read copyFromTexture:atlas sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0,0,0)
          sourceSize:MTLSizeMake(1024,1,512) toBuffer:out destinationOffset:OUTPUT
          destinationBytesPerRow:1024 destinationBytesPerImage:1024];
    [read endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    if (cb.status != MTLCommandBufferStatusCompleted) { NSLog(@"%@", cb.error); return NO; }
    const uint8_t *actual = out.contents;
    for (NSUInteger i=0; i<EXPECT; i++) {
        NSUInteger pixel = i/4, cell = pixel/(24*24), local = pixel%(24*24);
        NSUInteger j = ((cell/64*24 + local/24)*W + cell%64*24 + local%24)*4 + i%4;
        if (actual[j] != expected[i]) {
            fprintf(stderr,"arm %d byte %lu expected %u got %u\n",compact,i,expected[i],actual[j]);
            return NO;
        }
    }
    if (!compact) [last appendBytes:actual+OUTPUT length:ATLAS];
    else if (memcmp(last.bytes,actual+OUTPUT,ATLAS)) return NO;
    printf("passes %d taps %d atlas %lu input %lu readback %lu target %lu\n",
           compact ? 1 : 3,EXPECT,atlas.allocatedSize,src.allocatedSize,out.allocatedSize,target.allocatedSize);
    return YES;
}

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc != 2) return 1;
        NSData *file = [NSData dataWithContentsOfFile:[NSString stringWithUTF8String:argv[1]]];
        if (file.length != 2*SCREEN+EXPECT) return 1;
        id<MTLDevice> gpu = MTLCreateSystemDefaultDevice();
        id<MTLCommandQueue> queue = gpu.newCommandQueue;
        if (!gpu || !queue) { fprintf(stderr,"no Metal device\n"); return 1; }
        NSError *error = nil;
        id<MTLLibrary> lib = [gpu newLibraryWithSource:source options:nil error:&error];
        if (!lib) { NSLog(@"%@",error); return 1; }
        MTLRenderPipelineDescriptor *desc = [MTLRenderPipelineDescriptor new];
        desc.vertexFunction = [lib newFunctionWithName:@"vs"];
        desc.fragmentFunction = [lib newFunctionWithName:@"fs"];
        desc.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Uint;
        id<MTLRenderPipelineState> pipeline = [gpu newRenderPipelineStateWithDescriptor:desc error:&error];
        if (!pipeline) { NSLog(@"%@",error); return 1; }
        printf("%s\n",gpu.name.UTF8String);
        NSMutableData *last = [NSMutableData data];
        const uint8_t *bytes = file.bytes;
        for (int i=0; i<2; ++i) {
            if (!draw(queue,pipeline,bytes+i*SCREEN,i,bytes+2*SCREEN,last)) return 1;
        }
        puts("all taps and final atlas match");
        return 0;
    }
}
