#!/bin/sh
# VICTORY_METAL_SHADOW_PAIRS (tools/macos/metal-bridge.sh): the kernel that blurs two texels at once against the same blur
# done texel by texel, on made-up pictures: every radius it takes, both axes, both sizes of the source. And what it must
# leave to the title's program it leaves, the target untouched. Needs a Mac's GPU; no Wine, no game.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/shadow-pairs.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/test.m" <<'M'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <math.h>
#include <stdlib.h>

enum { SIDE = 256, DATA = 101, SLOTS = 128, SOURCE = 7 };

static void fail(const char *what, NSString *why) { printf("FAIL: %s: %s\n", what, why.UTF8String ?: "?"); exit(1); }

// The text of `static const char *<name> =`: its pieces.
static NSString *source(NSString *bridge, NSString *name)
{
    NSMutableString *text = [NSMutableString string];
    NSString *head = [NSString stringWithFormat:@"static const char *%@ =", name];
    int in = 0;
    for (NSString *line in [bridge componentsSeparatedByString:@"\n"]) {
        if (!in) { in = [line isEqualToString:head]; continue; }
        NSString *l = [line stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
        if (![l hasPrefix:@"\""]) break;
        NSUInteger end = [l rangeOfString:@"\"" options:NSBackwardsSearch].location;
        [text appendString:[[l substringWithRange:NSMakeRange(1, end - 1)] stringByReplacingOccurrencesOfString:@"\\n" withString:@"\n"]];
        if ([l hasSuffix:@";"]) return text;
    }
    fail("the bridge's text was not found", name);
    return nil;
}

// A tent of weights around each texel, one sample a step.
static NSString *const ONE_BY_ONE = @"#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "kernel void one_by_one(texture2d<float> input [[texture(0)]], texture2d<float, access::write> output [[texture(1)]],\n"
    "                       constant float &radius [[buffer(0)]], constant uint &vertical [[buffer(1)]], uint2 at [[thread_position_in_grid]]) {\n"
    "    constexpr sampler edge(coord::normalized, address::clamp_to_edge, filter::linear);\n"
    "    float3 sum = 0; float total = 0;\n"
    "    for (float off = -radius; off <= radius; off += 1) {\n"
    "        float weight = radius - abs(off);\n"
    "        float2 place = (float2(at) + 0.5f + (vertical ? float2(0, off) : float2(off, 0))) / 256.0f;\n"
    "        sum += weight * input.sample(edge, place, level(0)).xyz; total += weight;\n"
    "    }\n"
    "    output.write(float4(sum / total, 0), at);\n"
    "}\n";

int main(int argc, char **argv)
{
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        id<MTLCommandQueue> queue = [device newCommandQueue];
        NSError *e = nil;
        NSString *bridge = [NSString stringWithContentsOfFile:@(argv[1]) encoding:NSUTF8StringEncoding error:&e];
        MTLCompileOptions *co = [MTLCompileOptions new];
        co.mathMode = MTLMathModeSafe;
        id<MTLLibrary> ours = [device newLibraryWithSource:source(bridge, @"SHADOW_PAIRS_SOURCE") options:co error:&e];
        if (!ours) fail("the bridge's kernel", e.localizedDescription);
        id<MTLLibrary> plain = [device newLibraryWithSource:ONE_BY_ONE options:co error:&e];
        if (!plain) fail("the comparison's kernel", e.localizedDescription);
        id<MTLComputePipelineState> pair = [device newComputePipelineStateWithFunction:[ours newFunctionWithName:@"shadow_pair"] error:&e];
        id<MTLComputePipelineState> one = [device newComputePipelineStateWithFunction:[plain newFunctionWithName:@"one_by_one"] error:&e];
        if (!pair || !one) fail("a pipeline", e.localizedDescription);

        id<MTLTexture> (^picture)(int, int) = ^(int side, int levels) {
            MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float width:side height:side mipmapped:NO];
            d.mipmapLevelCount = levels;
            d.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
            d.storageMode = MTLStorageModeShared;
            id<MTLTexture> t = [device newTextureWithDescriptor:d];
            float *p = malloc(16 * side * side);
            for (int k = 0; k < 4 * side * side; k++) p[k] = drand48() < 0.02 ? 50 * drand48() : drand48();
            [t replaceRegion:MTLRegionMake2D(0, 0, side, side) mipmapLevel:0 withBytes:p bytesPerRow:16 * side];
            free(p);
            return t;
        };
        // The heap as the bridge has it: an address, a texture and a word more, a slot.
        id<MTLBuffer> heap = [device newBufferWithLength:SLOTS * 24 options:0], set = [device newBufferWithLength:2048 options:0];
        id<MTLBuffer> route = [device newBufferWithLength:16 options:0], counts = [device newBufferWithLength:48 options:0];
        memset(counts.contents, 0, 48);
        void (^bind)(id<MTLTexture>, id<MTLTexture>, uint64_t, float, float) = ^(id<MTLTexture> from, id<MTLTexture> to, uint64_t length, float radius, float step) {
            uint64_t *h = heap.contents;
            const MTLResourceID a = from.gpuResourceID, b = to.gpuResourceID;
            h[3 * DATA] = set.gpuAddress; h[3 * DATA + 2] = length;
            memcpy(&h[3 * SOURCE + 1], &a, 8); memcpy(&h[3 * SOURCE + 4], &b, 8);
            ((float *)set.contents)[271] = radius; ((float *)set.contents)[272] = step;
        };
        void (^run)(id<MTLTexture>, id<MTLTexture>, uint32_t) = ^(id<MTLTexture> from, id<MTLTexture> to, uint32_t vertical) {
            uint32_t root[10] = {0};
            root[5] = SOURCE << 5;
            memset(route.contents, 0xff, 16);
            id<MTLCommandBuffer> c = [queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [c computeCommandEncoder];
            [enc setComputePipelineState:pair];
            [enc setBuffer:heap offset:0 atIndex:0]; [enc setBytes:root length:40 atIndex:2]; [enc setBuffer:route offset:0 atIndex:3];
            [enc setBytes:&vertical length:4 atIndex:4];
            [enc setBuffer:heap offset:0 atIndex:5]; [enc setBuffer:heap offset:0 atIndex:6]; [enc setBuffer:counts offset:0 atIndex:7];
            [enc useResource:from usage:MTLResourceUsageRead]; [enc useResource:to usage:MTLResourceUsageWrite]; [enc useResource:set usage:MTLResourceUsageRead];
            [enc dispatchThreadgroups:MTLSizeMake(vertical ? 32 : 16, vertical ? 16 : 32, 1) threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
            [enc endEncoding]; [c commit]; [c waitUntilCompleted];
            if (c.error) fail("the kernel of pairs", c.error.localizedDescription);
        };
        const MTLRegion all = MTLRegionMake2D(0, 0, SIDE, SIDE);
        float *a = malloc(16 * SIDE * SIDE), *b = malloc(16 * SIDE * SIDE);
        double worst = 0;
        int cases = 0;
        for (int side = 256; side <= 512; side += 256)
            for (uint32_t vertical = 0; vertical < 2; vertical++)
                for (float radius = 1; radius <= 16; radius += 0.5f) {
                    id<MTLTexture> from = picture(side, 1), to = picture(SIDE, 1), want = picture(SIDE, 1);
                    bind(from, to, 1092, radius, 1.0f / 512);
                    run(from, to, vertical);
                    const uint32_t *r = route.contents;
                    if (r[0] != 0 || r[1] != 32 || r[2] != 1) fail("a case to be paired", [NSString stringWithFormat:@"was left: %u %u %u", r[0], r[1], r[2]]);
                    id<MTLCommandBuffer> c = [queue commandBuffer];
                    id<MTLComputeCommandEncoder> enc = [c computeCommandEncoder];
                    [enc setComputePipelineState:one];
                    [enc setTexture:from atIndex:0]; [enc setTexture:want atIndex:1]; [enc setBytes:&radius length:4 atIndex:0]; [enc setBytes:&vertical length:4 atIndex:1];
                    [enc dispatchThreadgroups:MTLSizeMake(32, 32, 1) threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
                    [enc endEncoding]; [c commit]; [c waitUntilCompleted];
                    [to getBytes:a bytesPerRow:16 * SIDE fromRegion:all mipmapLevel:0];
                    [want getBytes:b bytesPerRow:16 * SIDE fromRegion:all mipmapLevel:0];
                    for (int k = 0; k < 4 * SIDE * SIDE; k++) worst = fmax(worst, fabs((double)a[k] - b[k]) / fmax(fabs((double)b[k]), 1e-3));
                    cases++;
                }
        printf("%d blurs, two texels at once and one by one: the greatest difference %.6f of a value\n", cases, worst);
        if (!(worst < 1e-3)) fail("the pictures", @"differ by more than rounding");

        struct { int from, levels, to; uint64_t length; float radius, step; uint32_t why; const char *name; } left[] = {
            {128, 1, 256, 1092, 4, 1.0f / 512, 2, "a source of 128x128"}, {256, 2, 256, 1092, 4, 1.0f / 512, 2, "a source of two levels"},
            {256, 1, 128, 1092, 4, 1.0f / 512, 2, "a target of 128x128"}, {256, 1, 256, 1088, 4, 1.0f / 512, 1, "data too short"},
            {256, 1, 256, 1092, 17, 1.0f / 512, 3, "a radius of 17"},     {256, 1, 256, 1092, 1.25f, 1.0f / 512, 3, "a radius of 1.25"},
            {256, 1, 256, 1092, 4, 1.0f / 256, 3, "another step"},        {256, 1, 256, 1092, NAN, 1.0f / 512, 3, "no number"},
        };
        for (size_t i = 0; i < sizeof left / sizeof *left; i++) {
            id<MTLTexture> from = picture(left[i].from, left[i].levels), to = picture(left[i].to, 1);
            const MTLRegion whole = MTLRegionMake2D(0, 0, left[i].to, left[i].to);
            const size_t bytes = 16 * left[i].to * left[i].to;
            [to getBytes:b bytesPerRow:16 * left[i].to fromRegion:whole mipmapLevel:0];
            bind(from, to, left[i].length, left[i].radius, left[i].step);
            const uint32_t before = ((const uint32_t *)counts.contents)[4 + left[i].why];
            run(from, to, 1);
            [to getBytes:a bytesPerRow:16 * left[i].to fromRegion:whole mipmapLevel:0];
            const uint32_t *r = route.contents;
            if (r[0] != 32 || r[1] != 32 || r[2] != 1) fail(left[i].name, @"was not left to the title's program");
            if (((const uint32_t *)counts.contents)[4 + left[i].why] != before + 1) fail(left[i].name, @"was counted for another reason");
            if (memcmp(a, b, bytes)) fail(left[i].name, @"the target was written");
        }
        printf("shadow-pairs: done\n");
    }
    return 0;
}
M
clang -O2 -fobjc-arc -Wall -Werror -framework Metal -framework Foundation "$tmp/test.m" -o "$tmp/test"
"$tmp/test" "$here/metal-bridge.sh"
