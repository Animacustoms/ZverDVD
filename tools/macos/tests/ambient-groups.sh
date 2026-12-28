#!/bin/sh
# VICTORY_METAL_AMBIENT_GROUPS (tools/macos/metal-bridge.sh): how far the light gathered by groups of cells is from the
# one gathered cell by cell, by the bridge's own kernels on made-up scenes. Needs a Mac's GPU; no Wine, no game.
# It says figures and sets no limit: whether the light is good enough is seen in the game. It fails where a kernel does
# not build or gives no number. Three rounds: the cells as they are, and with VICTORY_AMBIENT_LAYERS=1 and =48.
#   ambient-groups.sh [turns of the timing, 0: none]
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/ambient-groups.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/test.m" <<'M'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <math.h>
#include <stdlib.h>

enum { W = 1280, H = 720, CX = 64, CY = 36, CELLS = 2304, PX = 160, PY = 90, BOXES = 70 };
typedef struct {
    float level, strength, radius, near_z, tan_y, follow, most;
    uint32_t width, height, flat;
    float air;
    uint32_t slices;
    float jump, fresh, dt, held, mean_part, turn, least_part, most_part, sky_gain, sky_least, sky_power, floor_r, floor_g, floor_b;
    uint32_t sky_width, sky_height;
    float reflect_least;
} AmbientSet;

static void fail(const char *what, NSString *why) { printf("FAIL: %s: %s\n", what, why.UTF8String ?: "?"); exit(1); }

// The text of `static const char *<name> =`: its pieces, the comment lines between them left out.
static NSString *source(NSString *bridge, NSString *name)
{
    NSMutableString *text = [NSMutableString string];
    NSString *head = [NSString stringWithFormat:@"static const char *%@ =", name];
    int in = 0;
    for (NSString *line in [bridge componentsSeparatedByString:@"\n"]) {
        if (!in) { in = [line isEqualToString:head]; continue; }
        NSString *l = [line stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
        if ([l hasPrefix:@"//"]) continue;
        if (![l hasPrefix:@"\""]) break;
        NSUInteger end = [l rangeOfString:@"\"" options:NSBackwardsSearch].location;
        [text appendString:[[l substringWithRange:NSMakeRange(1, end - 1)] stringByReplacingOccurrencesOfString:@"\\n" withString:@"\n"]];
        if ([l hasSuffix:@";"]) return text;
    }
    fail("the bridge's text was not found", name);
    return nil;
}

static float luma_of(uint32_t v)
{
    const float e = exp2f((float)(v >> 27) - 24.0f);
    return (0.2126f * (v & 511u) + 0.7152f * ((v >> 9) & 511u) + 0.0722f * ((v >> 18) & 511u)) * e;
}
static int by_size(const void *a, const void *b) { const double x = *(const double *)a, y = *(const double *)b; return x < y ? -1 : x > y; }

// Scene 0, a street: ground, poles, houses, lamps to 220 m. 1, a room with things and lamps. 2, the worst: depth and light at
// random in tiles of 8x8.
static void draw(int scene, const AmbientSet *s, float *depth, __fp16 *light)
{
    static float box[BOXES][7];
    srand48(7);
    const float big = scene == 0 ? 1.0f : 0.08f;
    for (int k = 0; k < BOXES; k++) {
        float *b = box[k];
        const float z = scene == 0 ? 3 + 220 * powf(drand48(), 2) : 1.2f + 7 * drand48(), x = (drand48() * 2 - 1) * (scene == 0 ? 6 + z * 0.7f : 2.8f);
        const int pole = k % 3 == 0, lamp = k % 4 == 0;
        const float half = pole ? 0.08f : (0.8f + 6 * drand48()) * big, high = (pole ? 6 : 2 + 25 * drand48() * drand48()) * (scene == 0 ? 1 : 0.1f);
        const float low = lamp && !pole ? 1 + 4 * drand48() * big : -1.6f;
        const float made[7] = {x - half, low, z, x + half, lamp && !pole ? low + 0.4f : low + high, z + 2 * half, lamp ? 30.0f : 0.05f + 0.6f * drand48()};
        memcpy(b, made, sizeof made);
    }
    for (int y = 0; y < H; y++)
        for (int x = 0; x < W; x++) {
            float z = 1000.0f, bright = 1.0f;
            if (scene == 2) {
                uint32_t h = (uint32_t)(x / 8) * 73856093u ^ (uint32_t)(y / 8) * 19349663u;
                h ^= h >> 13; h *= 0x5bd1e995u; h ^= h >> 15;
                z = 0.5f * powf(1200.0f, (h & 1023) / 1023.0f);
                bright = (h >> 10 & 63) == 0 ? 20.0f : 0.05f + (h >> 16 & 255) / 255.0f;
            } else {
                const float ray[3] = {((x + 0.5f) / W * 2 - 1) * s->tan_y * W / H, -((y + 0.5f) / H * 2 - 1) * s->tan_y, 1.0f};
                if (ray[1] < 0) z = fminf(z, 1.6f / -ray[1]);
                if (scene == 1) {
                    if (ray[1] > 0) z = fminf(z, 1.2f / ray[1]);
                    z = fminf(fminf(z, 3.0f / fmaxf(fabsf(ray[0]), 1e-4f)), 9.0f);
                    bright = z >= 8.99f ? 0.3f : 0.1f;
                }
                for (int k = 0; k < BOXES; k++) {
                    float in = 0.05f, out = 1e9f;
                    for (int c = 0; c < 3; c++) {
                        const float per = 1.0f / (fabsf(ray[c]) < 1e-6f ? 1e-6f : ray[c]), a = box[k][c] * per, b = box[k][c + 3] * per;
                        in = fmaxf(in, fminf(a, b)); out = fminf(out, fmaxf(a, b));
                    }
                    if (in < out && in < z) { z = in; bright = box[k][6]; }
                }
                if (z >= 999.0f) bright = 0.02f;
            }
            depth[y * W + x] = s->near_z / z;
            __fp16 *p = light + 4 * (y * W + x);
            p[0] = bright * (0.2f + 0.8f * x / W); p[1] = bright * (0.3f + 0.5f * y / H); p[2] = bright * 0.4f; p[3] = 1.0f;
        }
}

int main(int argc, const char **argv)
{
    @autoreleasepool {
        const int turns = argc > 2 ? atoi(argv[2]) : 0;
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) { printf("SKIPPED: no GPU\n"); return 0; }
        id<MTLCommandQueue> q = [dev newCommandQueue];
        NSString *bridge = [NSString stringWithContentsOfFile:@(argv[1]) encoding:NSUTF8StringEncoding error:nil];
        for (int round = 0; round < 3; round++) {
        const int layers = round == 0 ? 0 : round == 1 ? 1 : 48;
        const int all_groups = layers == 0 ? 16 * 9 : layers == 1 ? 2 * 16 * 9 : 2 * 12 * 7;
        NSString *text = [source(bridge, @"AMBIENT_SOURCE") stringByAppendingString:source(bridge, layers ? @"AMBIENT_LAYER_GROUPS_SOURCE" : @"AMBIENT_GROUPS_SOURCE")];
        printf("%s\n", layers == 0 ? "one layer a cell, 64x36 cells" : layers == 1 ? "two layers a cell, 64x36 cells" : "two layers a cell, 48x27 cells");
        NSError *e = nil;
        MTLCompileOptions *bare = [MTLCompileOptions new], *co = [MTLCompileOptions new];
        bare.preprocessorMacros = @{@"AMBIENT_LAYERS": @(layers)};
        co.preprocessorMacros = @{@"AMBIENT_LAYERS": @(layers), @"AMBIENT_DEPTH_CACHE": @1};
        id<MTLLibrary> lib = [dev newLibraryWithSource:text options:bare error:&e], cached = [dev newLibraryWithSource:text options:co error:&e];
        if (!lib || !cached) fail("the kernels do not build", e.localizedDescription);
        id<MTLComputePipelineState> (^pipe)(id<MTLLibrary>, NSString *) = ^(id<MTLLibrary> l, NSString *name) {
            NSError *pe = nil;
            id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:[l newFunctionWithName:name] error:&pe];
            if (!p) fail(name.UTF8String, pe.localizedDescription);
            return p;
        };
        id<MTLComputePipelineState> keep = pipe(lib, @"ambient_keep"), mean = pipe(lib, @"ambient_mean"), place = pipe(lib, @"ambient_place"),
            raise = pipe(lib, @"ambient_raise"), group = pipe(lib, @"ambient_groups");
        // Cell by cell, by groups, by groups with the depth kept.
        id<MTLComputePipelineState> gather[3] = {pipe(lib, @"ambient_gather"), pipe(lib, @"ambient_gather_groups"), pipe(cached, @"ambient_gather_groups")};

        AmbientSet s = {.level = 0.75f, .strength = 1.0f, .radius = 0.6f, .near_z = 0.1f, .tan_y = 0.45f, .follow = 0.25f, .width = W, .height = H,
                        .dt = 0.25f, .held = 0.5f, .mean_part = 0.2f, .turn = 1.2f, .least_part = 0.2f, .most_part = 2.5f, .sky_power = 1.0f,
                        .slices = 1 /* the number of the frame (layers) */};
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float width:W height:H mipmapped:NO];
        td.storageMode = MTLStorageModeShared;
        id<MTLTexture> depth = [dev newTextureWithDescriptor:td];
        td.pixelFormat = MTLPixelFormatRGBA16Float;
        id<MTLTexture> radiance = [dev newTextureWithDescriptor:td];
        td.pixelFormat = MTLPixelFormatR32Uint;
        td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        id<MTLTexture> light = [dev newTextureWithDescriptor:td];
        id<MTLBuffer> cells = [dev newBufferWithLength:(8 * CELLS + 5 + 576) * 16 options:MTLResourceStorageModeShared];
        id<MTLBuffer> points = [dev newBufferWithLength:PX * PY * 48 options:MTLResourceStorageModeShared];
        id<MTLBuffer> kept_z = [dev newBufferWithLength:PX * PY * 4 options:MTLResourceStorageModeShared];
        id<MTLBuffer> groups = [dev newBufferWithLength:2 * 16 * 9 * 32 options:MTLResourceStorageModeShared];

        // The steps, one after the other, in a command buffer of their own; its GPU time in ms.
        typedef struct { __unsafe_unretained id<MTLComputePipelineState> p; MTLSize n, each; } Step;
        double (^run)(const Step *, int) = ^double(const Step *steps, int n) {
            id<MTLCommandBuffer> cb = [q commandBuffer];
            id<MTLComputeCommandEncoder> ce = [cb computeCommandEncoder];
            [ce setBuffer:cells offset:0 atIndex:0]; [ce setBuffer:points offset:0 atIndex:1]; [ce setBytes:&s length:sizeof s atIndex:2];
            [ce setBuffer:kept_z offset:0 atIndex:3]; [ce setBuffer:groups offset:0 atIndex:4];
            for (int i = 0; i < n; i++) {
                [ce setComputePipelineState:steps[i].p];
                [ce setTexture:steps[i].p == raise ? light : nil atIndex:0];
                [ce setTexture:steps[i].p == keep ? radiance : depth atIndex:1];
                [ce setTexture:radiance atIndex:2];
                [ce dispatchThreadgroups:steps[i].n threadsPerThreadgroup:steps[i].each];
                [ce memoryBarrierWithScope:MTLBarrierScopeBuffers | MTLBarrierScopeTextures];
            }
            [ce endEncoding]; [cb commit]; [cb waitUntilCompleted];
            if (cb.error) fail("the GPU", cb.error.localizedDescription);
            return (cb.GPUEndTime - cb.GPUStartTime) * 1e3;
        };
        const MTLSize one = {1, 1, 1}, g84 = {8, 4, 1}, by_cells = {CX / 8, CY / 4, 1};
        // (The layers are parted by a frame's placing and get their light from its keeping: so the placing goes first there.)
        const Step before[4] = {{place, by_cells, g84}, {keep, by_cells, g84}, {mean, one, one}, {place, by_cells, g84}};
        const Step grouping = {group, {2, 3, 1}, g84}, shade = {raise, {W / 8, H / 8, 1}, {8, 8, 1}};
        const MTLSize by_points = {PX / 8, PY / 2, 1}, g82 = {8, 2, 1};
        const Step plain[1] = {{gather[0], by_points, g82}}, far[2] = {grouping, {gather[1], by_points, g82}}, far_kept[2] = {grouping, {gather[2], by_points, g82}};

        float *dz = malloc(4 * W * H), *was = malloc(PX * PY * 48), *mine = malloc(PX * PY * 48);
        __fp16 *rad = malloc(8 * W * H);
        uint32_t *exact = malloc(4 * W * H), *got = malloc(4 * W * H);
        double *off = malloc(sizeof(double) * W * H);
        static const char *const scenes[3] = {"a street", "a room", "at random"};
        for (int scene = 0; scene < 3; scene++) {
            draw(scene, &s, dz, rad);
            [depth replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 withBytes:dz bytesPerRow:4 * W];
            [radiance replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 withBytes:rad bytesPerRow:8 * W];
            memset(cells.contents, 0, cells.length);
            run(layers ? before : before + 1, layers ? 4 : 3);
            run(plain, 1); memcpy(was, points.contents, PX * PY * 48);
            run(&shade, 1); [light getBytes:exact bytesPerRow:4 * W fromRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0];
            run(far, 2); memcpy(mine, points.contents, PX * PY * 48);
            run(&shade, 1); [light getBytes:got bytesPerRow:4 * W fromRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0];
            run(far_kept, 2);
            if (memcmp(mine, points.contents, PX * PY * 48)) fail(scenes[scene], @"with the depth kept the points are others");
            const float *g = groups.contents, *z = kept_z.contents;
            int alone = 0;
            for (int n = 0; n < all_groups; n++) alone += g[8 * n + 7] >= 1e12f;
            for (int k = 0; k < PX * PY * 12; k++) if (!isfinite(mine[k])) fail(scenes[scene], @"a point is no number");
            for (int k = 0; k < PX * PY; k++) if (!(z[k] > 0)) fail(scenes[scene], @"a point's depth was not kept");
            double sum = 0, sum_got = 0, tile = 0;
            int past[3] = {0};
            for (int k = 0; k < W * H; k++) {
                const double a = luma_of(exact[k]), b = luma_of(got[k]);
                off[k] = fabs(a - b) / fmax(a, 1e-6);
                sum += a; sum_got += b;
                past[0] += off[k] > 0.0035; past[1] += off[k] > 0.01; past[2] += off[k] > 0.05;
            }
            for (int ty = 0; ty < H / 8; ty++)
                for (int tx = 0; tx < W / 8; tx++) {
                    double a = 0, b = 0;
                    for (int k = 0; k < 64; k++) { const int at = (ty * 8 + k / 8) * W + tx * 8 + k % 8; a += luma_of(exact[at]); b += luma_of(got[at]); }
                    tile = fmax(tile, fabs(a - b) / fmax(a, 1e-6));
                }
            qsort(off, W * H, sizeof *off, by_size);
            printf("%s: the greatest difference %.2f %% in a texel, %.2f %% in a tile of 8x8, 99.9 %% of the texels within %.2f %%; more than 0.35 %% off: %.3f %% of the texels, "
                   "1 %%: %.3f %%, 5 %%: %.3f %%; the whole %+.3f %%; %d of %d groups have a lamp, %.0f cells something far\n",
                   scenes[scene], off[W * H - 1] * 100, tile * 100, off[(int)(W * H * 0.999)] * 100, past[0] * 100.0 / (W * H), past[1] * 100.0 / (W * H),
                   past[2] * 100.0 / (W * H), (sum_got / sum - 1) * 100, alone, all_groups, layers ? ((const float *)cells.contents)[4 * (8 * CELLS + 4)] : 0.0f);
            if (turns > 0) {
                double *t = malloc(sizeof(double) * 2 * turns);
                for (int i = -5; i < turns; i++) { const double a = run(plain, 1), b = run(far, 2); if (i >= 0) { t[i] = a; t[turns + i] = b; } }
                qsort(t, turns, sizeof *t, by_size); qsort(t + turns, turns, sizeof *t, by_size);
                printf("%s: the gather %.3f ms cell by cell, %.3f ms by groups (medians of %d)\n", scenes[scene], t[turns / 2], t[turns + turns / 2], turns);
                free(t);
            }
        }
        free(dz); free(was); free(mine); free(rad); free(exact); free(got); free(off);
        }
        printf("ambient-groups: done\n");
    }
    return 0;
}
M
clang -O2 -fobjc-arc -Wall -Werror -framework Metal -framework Foundation "$tmp/test.m" -o "$tmp/test"
"$tmp/test" "$here/metal-bridge.sh" "${1:-0}"
