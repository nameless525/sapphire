// Build as its own translation unit with the same switches as layouts.m.
// Keep a live private buffer and all 12 textures, including each distinct
// capture attachment, without aliases. No queue or rendering. The host
// budget is external. Placement evidence is local to the native backend.
#include "descriptors.h"
#include <string.h>

static const Texture *lookup(const char *name) {
    for (size_t i = 0; i < sizeof textures / sizeof textures[0]; i++) {
        if (!strcmp(textures[i].name, name)) return &textures[i];
    }
    return NULL;
}

static BOOL place(id<MTLDevice> device, const char *capture) {
    const char *list[] = {
        "hi8_snow", "rf1_cube", "rf1_pack", "hi57_square", "hi5_l4", "hi5_l3",
        "cr3_vat", "rf1_depth", capture, "gi1_native_dir", "gi1_native_rgb", "cr3_bmt_slice"
    };
    const NSUInteger count = sizeof list / sizeof list[0];
    const NSUInteger page = 16384, limit = 30 * page, length = 10 * page;
    MTLHeapDescriptor *hd = [MTLHeapDescriptor new];
    hd.type = MTLHeapTypePlacement;
    hd.storageMode = MTLStorageModePrivate;
    hd.hazardTrackingMode = MTLHazardTrackingModeTracked;
    hd.size = limit;
    id<MTLHeap> heap = [device newHeapWithDescriptor:hd];
    id<MTLBuffer> buffer = [device newBufferWithLength:length options:MTLResourceStorageModePrivate];
    if (!heap || heap.type != hd.type || heap.storageMode != hd.storageMode ||
        heap.hazardTrackingMode != hd.hazardTrackingMode || !buffer ||
        buffer.storageMode != MTLStorageModePrivate || buffer.length != length ||
        buffer.heap || buffer.allocatedSize < length) return NO;
    NSMutableArray<id<MTLTexture>> *live = [NSMutableArray arrayWithCapacity:count];
    NSUInteger end = 0;
    for (NSUInteger i = 0; i < count; i++) {
        const Texture *t = lookup(list[i]);
        if (!t || t->storage != hd.storageMode) return NO;
        MTLTextureDescriptor *d = textureDescriptor(*t);
        d.hazardTrackingMode = hd.hazardTrackingMode;
        MTLSizeAndAlign q = [device heapTextureSizeAndAlignWithDescriptor:d];
        if (!q.size || !q.align || q.align > limit || q.size > limit) return NO;
        NSUInteger offset = (end + q.align - 1) / q.align * q.align;
        if (offset < end || offset + q.size > MIN(limit, heap.size)) return NO;
        id<MTLTexture> a = [heap newTextureWithDescriptor:d offset:offset];
        if (!a || a.heap != heap || a.heapOffset != offset || a.allocatedSize > q.size ||
            !matchesTexture(a, *t) || !a.allocatedSize ||
            a.hazardTrackingMode != hd.hazardTrackingMode) return NO;
        end = offset + q.size;
        [live addObject:a];
        printf("%s,%s,%lu,%lu,%lu,%lu,%lu\n", capture, t->name, offset, q.align,
               q.size, a.allocatedSize, end);
    }
    printf("%s,heap,%lu,%lu,%lu,%lu,%lu\n", capture, heap.size, heap.usedSize,
           heap.currentAllocatedSize, buffer.allocatedSize, end);
    return live.count == count && heap.size == limit && heap.currentAllocatedSize <= limit &&
           heap.usedSize <= limit && buffer.allocatedSize <= length;
}

int main(void) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device || ![device supportsFamily:MTLGPUFamilyApple7]) return 2;
        puts("capture,name,offset_or_heap_size,align_or_heap_used,required_or_heap_current,allocated_or_buffer,end");
        @autoreleasepool { if (!place(device, "rf1_r11")) return 1; }
        @autoreleasepool { if (!place(device, "rf1_rgba16")) return 1; }
        return fflush(stdout) == 0 && !ferror(stdout) ? 0 : 1;
    }
}
