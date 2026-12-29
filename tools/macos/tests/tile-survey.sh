#!/bin/sh
# Tests the survey of tile sizes in tools/macos/metal-bridge.sh (VICTORY_METAL_TILE_SURVEY): the kind of a pass, that its
# size goes by chance and only where the tile memory holds it, the sums, and that every size draws the same picture (small
# targets, a few ms of the GPU). No Wine and no game. Usage: tools/macos/tests/tile-survey.sh
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/forjavi-tile-survey.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
{
    sed -nE 's/^    (K_PASS|K_END_PASS|K_DRAW|K_DRAW_INDEXED|K_DRAW_MESH|K_DRAW_GEOMETRY|K_INDIRECT) = ([0-9]+),.*/enum { \1 = \2 };/p' "$here/metal-bridge.sh"
    sed -n '/^\/\/ tile survey: begin/,/^\/\/ tile survey: end/p' "$here/metal-bridge.sh"
} > "$tmp/bridge-part.h"
cat > "$tmp/t.m" <<'TEST'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
typedef unsigned long long u64;
#include "bridge-part.h"
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "tile-survey: line %d: %s\n", __LINE__, #x); return 1; } } while (0)
#define HEAD(k, l) ((u64)(k) | (u64)(l) << 16)
int main(void)
{
    @autoreleasepool {
        CHECK(tile_survey());
        u64 o[52] = {0};
        o[48] = 1664; o[49] = 936; o[50] = 1; o[0] = 7; o[5] = 8; o[40] = 9;
        const u64 w[] = {HEAD(K_DRAW, 6), 4, 0, 12, 16, 0, HEAD(K_DRAW_INDEXED, 9), 4, 0, 0, 0, 0, 20, 0, 0,
                         HEAD(K_DRAW_MESH, 7), 1, 1, 1, 1, 1, 1, HEAD(K_END_PASS, 1), HEAD(K_DRAW, 6), 4, 0, 12, 99, 0};
        const u64 words = sizeof w / sizeof *w, k = tv_kind(o, w, 0, words);
        CHECK((k & 0xffff) == 1664 && (k >> 16 & 0xffff) == 936 && (k >> 32 & 15) == 2 && (k >> 36 & 1) == 1);
        CHECK((k >> 37 & 31) == 2 && (k >> 42 & 63) == 6 && k >> 63 == 1); // 3 draws, 36 instances; not the next pass's
        CHECK(tv_kind(o, (const u64[]){HEAD(K_DRAW, 6), 4}, 0, 2) >> 37 == 1ull << 26); // a command cut short is not read
        unsigned n[4] = {0};
        for (u64 f = 0; f < 30000; f++) n[tv_side(k, 1, 0, f)]++;
        CHECK(!n[0] && n[1] > 9000 && n[2] > 9000 && n[3] > 9000);
        const u64 full = (k & ~(15ull << 32)) | 8ull << 32;
        for (u64 f = 0; f < 3000; f++) { CHECK(!tv_side(k, 4, 0, f)); CHECK(tv_side(full, 1, 0, f) != 3); }
        // Two kinds in one frame do not go together.
        unsigned same = 0;
        for (u64 f = 0; f < 30000; f++) same += tv_side(k, 1, 0, f) == tv_side(k ^ 1ull << 37, 1, 0, f);
        CHECK(same > 9000 && same < 11000);
        tv_add(k, 1, 2); tv_add(k, 1, 4); tv_add(k, 3, 1);
        int found = 0;
        for (int i = 0; i < 512; i++) if (tv[i].key == k) { found++; CHECK(tv[i].n[0] == 2 && tv[i].ms[0] == 6 && tv[i].sq[0] == 20 && tv[i].n[2] == 1 && !tv[i].n[1]); }
        CHECK(found == 1);
        tv_say();
        for (u64 i = 1; i <= 600; i++) tv_add(i | 1ull << 63, 1, 1);
        CHECK(tv_left == 88);
        id<MTLDevice> d = MTLCreateSystemDefaultDevice();
        if (!d) { puts("tile-survey: no Metal device: the picture not looked at"); return 0; }
        NSError *e = nil;
        id<MTLLibrary> l = [d newLibraryWithSource:@"#include <metal_stdlib>\nusing namespace metal; struct O{float4 p[[position]];uint i[[flat]];};"
            "vertex O v(uint v[[vertex_id]],uint i[[instance_id]]){uint h=i*2654435761u;float2 c=float2(h&1023,h>>10&1023)/512-1;O o;"
            "o.p=float4(c+float2(v&1,v>>1)*.05,float(h>>20&255)/256,1);o.i=i+1;return o;}"
            "struct T{uint2 a[[color(0)]];float4 b[[color(1)]];};"
            "fragment T f(O o[[stage_in]]){return T{uint2(o.i,uint(o.p.x)),float4(fract(o.p.xyz/64),.25)};}" options:nil error:&e];
        MTLRenderPipelineDescriptor *pd = [MTLRenderPipelineDescriptor new];
        pd.vertexFunction = [l newFunctionWithName:@"v"]; pd.fragmentFunction = [l newFunctionWithName:@"f"];
        pd.colorAttachments[0].pixelFormat = MTLPixelFormatRG32Uint; pd.colorAttachments[1].pixelFormat = MTLPixelFormatRGBA16Float;
        pd.colorAttachments[1].blendingEnabled = YES; pd.colorAttachments[1].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        pd.colorAttachments[1].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        id<MTLRenderPipelineState> ps = [d newRenderPipelineStateWithDescriptor:pd error:&e];
        CHECK(ps);
        MTLDepthStencilDescriptor *dd = [MTLDepthStencilDescriptor new];
        dd.depthCompareFunction = MTLCompareFunctionLess; dd.depthWriteEnabled = YES;
        id<MTLDepthStencilState> ds = [d newDepthStencilStateWithDescriptor:dd];
        id<MTLCommandQueue> q = [d newCommandQueue];
        enum { W = 333, H = 190 };
        id<MTLBuffer> out[3][2];
        for (int s = 0; s < 3; s++) {
            MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor new];
            id<MTLTexture> c[2];
            for (int i = 0; i < 3; i++) {
                MTLTextureDescriptor *t = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:i == 0 ? MTLPixelFormatRG32Uint : i == 1 ? MTLPixelFormatRGBA16Float : MTLPixelFormatDepth32Float
                                                                                             width:W height:H mipmapped:NO];
                t.usage = MTLTextureUsageRenderTarget; t.storageMode = MTLStorageModePrivate;
                id<MTLTexture> x = [d newTextureWithDescriptor:t];
                if (i < 2) { c[i] = x; p.colorAttachments[i].texture = x; p.colorAttachments[i].loadAction = MTLLoadActionClear; p.colorAttachments[i].storeAction = MTLStoreActionStore; }
                else { p.depthAttachment.texture = x; p.depthAttachment.loadAction = MTLLoadActionClear; p.depthAttachment.clearDepth = 1; }
            }
            if (s) { p.tileWidth = s == 1 ? 16 : 32; p.tileHeight = 16; }
            id<MTLCommandBuffer> b = [q commandBuffer];
            id<MTLRenderCommandEncoder> r = [b renderCommandEncoderWithDescriptor:p];
            [r setRenderPipelineState:ps]; [r setDepthStencilState:ds];
            [r drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4 instanceCount:5000];
            [r endEncoding];
            id<MTLBlitCommandEncoder> x = [b blitCommandEncoder];
            for (int i = 0; i < 2; i++) {
                out[s][i] = [d newBufferWithLength:W * H * 8 options:MTLResourceStorageModeShared];
                [x copyFromTexture:c[i] sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(W, H, 1)
                          toBuffer:out[s][i] destinationOffset:0 destinationBytesPerRow:W * 8 destinationBytesPerImage:W * H * 8];
            }
            [x endEncoding]; [b commit]; [b waitUntilCompleted];
            CHECK(!b.error);
        }
        unsigned drawn = 0;
        for (int i = 0; i < W * H; i++) drawn += ((const u64 *)out[0][0].contents)[i] != 0;
        CHECK(drawn > W * H / 2);
        for (int s = 1; s < 3; s++) for (int i = 0; i < 2; i++) CHECK(!memcmp(out[0][i].contents, out[s][i].contents, W * H * 8));
        printf("tile-survey: ok (%u pixels drawn, the same with every size)\n", drawn);
    }
    return 0;
}
TEST
clang -fobjc-arc -Wall -Werror -framework Foundation -framework Metal "$tmp/t.m" -o "$tmp/t"
VICTORY_METAL_TILE_SURVEY=1 "$tmp/t" 2> "$tmp/said" || { cat "$tmp/said" >&2; exit 1; }
grep -q 'tile survey: 1664x936 colors 2 depth 1 drawbits 2 instbits 6 | driver 2 6.0000 20.000000 | 16x16 0 0.0000 0.000000 | 32x16 1 1.0000 1.000000$' "$tmp/said" \
    || { echo "tile-survey: not the line looked for:" >&2; cat "$tmp/said" >&2; exit 1; }
echo 'tile-survey: the lines are right'
