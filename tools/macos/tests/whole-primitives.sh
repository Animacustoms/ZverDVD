#!/bin/sh
# Tests VICTORY_METAL_WHOLE_PRIMITIVES in tools/macos/metal-bridge.sh: the two programs on the GPU that look at what memory
# tells a draw (`clamp_batch`, `clamp_ones`), with thousands of made-up records against the same sums on the processor. With
# the switch a draw without a whole primitive and one left out for the budget have 0 vertices and 0 instances, and the
# budget's bytes say how many had instances; without it every record is what it was and nothing more is written.
# After HybridMac bad93e5 (tools/macos/tests/draw-told.sh, bobaknabe, GPL-3.0-or-later), changed.
# Needs a Metal device; no Wine and no game.
# Usage: tools/macos/tests/whole-primitives.sh [rounds, 3000]
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
bridge="$here/metal-bridge.sh"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/forjavi-whole-primitives.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
{
cat <<'TEST'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef unsigned long long u64;
TEST
sed -n '/^\/\/ VICTORY_METAL_WHOLE_PRIMITIVES=1 (off/,/^    "}\\n";/p' "$bridge"
sed -n '/^static const char \*LEAN_CLAMP_SOURCE =/,/^    "}\\n";/p' "$bridge"
sed -n '/^struct clamp_job {/,/^_Static_assert(sizeof(struct clamp_job)/p' "$bridge"
cat <<'TEST'
enum { JOBS = 32, RECORDS = 200, HEAD = 16, WORDS = 8, ROOM = JOBS * RECORDS * WORDS };
static uint32_t any(uint32_t below) { static uint32_t dice = 9; dice = dice * 1664525 + 1013904223; return (dice >> 8) % below; }
static uint32_t told_number(void)
{
    static const uint32_t some[] = { 0, 0, 1, 1, 2, 2, 3, 4, 5, 6, 7, 36, 1000, 3445, 65535, 65536, 1 << 20, (1 << 23) - 1, 1 << 23, 1 << 24, (1 << 24) + 1, 1 << 26, 8000000, 0x7fffffff, 0xffffffff };
    return any(3) ? some[any(sizeof some / sizeof *some)] : any(2) ? any(200) : any(70000);
}
static uint32_t least_of_two(uint32_t a, uint32_t b) { return a < b ? a : b; }
// What a record comes to, and its cost.
static uint32_t looked_at(const uint32_t *a, uint32_t *d, const struct clamp_job *j)
{
    if (j->kind == 2 || j->kind == 3) {
        uint32_t x, y, z;
        if (j->kind == 2) {
            x = a[0] <= j->widest ? a[0] : 65535; y = least_of_two(a[1], 65535); z = least_of_two(a[2], 65535);
            if ((y && x > (1u << 20) / y) || (z && x * y > (1u << 20) / z)) x = y = z = 0;
        } else { x = least_of_two(a[0], 65535); y = least_of_two(a[1], 1); z = least_of_two(a[2], 1); }
        d[0] = x; d[1] = y; d[2] = z; d[3] = d[4] = 0;
        return x * y * z * (j->kind == 2 ? 64 : 128);
    }
    uint32_t count = least_of_two(a[0], 1u << 24);
    if (j->kind == 0 && j->vertices == 1) count = count / 3 * 6;
    uint32_t instances = least_of_two(a[1], (1u << 26) / (count ? count : 1));
    if (j->least && (count < j->least || !instances)) count = instances = 0;
    d[0] = count; d[1] = instances; d[2] = a[2]; d[3] = a[3]; d[4] = j->kind == 1 || j->kind == 5 ? a[4] : 0;
    if (j->kind >= 4) {
        const uint32_t x = count && instances && j->vertices ? (count + j->vertices - 1) / j->vertices : 0;
        d[5] = x; d[6] = x ? instances : 0; d[7] = x ? 1 : 0;
    }
    return count * instances;
}
static void left_out(uint32_t *d, const struct clamp_job *j)
{
    d[0] = 0;
    if (j->least) d[1] = 0;
    if (j->kind >= 4) d[5] = d[6] = d[7] = 0;
}
int main(int argc, char **argv)
{
    @autoreleasepool {
    const int on = !strcmp(argv[1], "on"), rounds = atoi(argv[2]);
    (void)wp_told; // (the bridge's own count of the GPU's)
    if (wp_on() != on) { printf("the switch is %d, not %d\n", wp_on(), on); return 1; }
    // The table, and direct draws.
    static const uint32_t fewest[5] = { 1, 2, 2, 3, 3 }; // a point, a line, a strip of lines, a triangle, a strip of triangles
    for (u64 p = 0; p < 5; p++) for (u64 n = 0; n < 5; n++) {
        const u64 before = atomic_load(&wp_direct);
        const int less = on && n < fewest[p];
        if (wp_leaves(p, n, 7) != less || atomic_load(&wp_direct) != before + (u64)less || wp_leaves(p, n, 0) != less) { printf("primitive %llu with %llu vertices\n", p, n); return 1; }
    }
    if (atomic_load(&wp_direct) != (on ? 11u : 0) || atomic_load(&wp_most) != (on ? 7u : 0)) { printf("direct ones counted: %llu\n", atomic_load(&wp_direct)); return 1; }

    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    if (!device) { printf("no Metal device\n"); return 1; }
    id<MTLComputePipelineState> pipe[2];
    for (int one = 0; one < 2; one++) {
        NSError *e = nil;
        NSString *text = @(CLAMP_SOURCE);
        if (one) text = [text stringByAppendingString:@(LEAN_CLAMP_SOURCE)];
        id<MTLLibrary> l = [device newLibraryWithSource:text options:nil error:&e];
        id<MTLFunction> f = [l newFunctionWithName:one ? @"clamp_ones" : @"clamp_batch"];
        pipe[one] = f ? [device newComputePipelineStateWithFunction:f error:&e] : nil;
        if (!pipe[one]) { printf("%s was not built: %s\n", one ? "clamp_ones" : "clamp_batch", e.localizedDescription.UTF8String); return 1; }
    }
    const int lean = pipe[1].threadExecutionWidth == 32;
    const MTLResourceOptions how = MTLResourceStorageModeShared;
    id<MTLBuffer> in = [device newBufferWithLength:JOBS * RECORDS * 20 options:how], counts = [device newBufferWithLength:4 * JOBS options:how],
        jobs = [device newBufferWithLength:JOBS * sizeof(struct clamp_job) options:how], out = [device newBufferWithLength:HEAD + 4 * ROOM options:how];
    id<MTLCommandQueue> q = [device newCommandQueue];
    uint32_t *should = malloc(4 * ROOM);
    long seen = 0, empty = 0, cut = 0;
    for (int round = 0; round < rounds; round++) @autoreleasepool {
        // Up to 32 jobs of one record, or one job of up to 200: so the order in which the budget is spent is known.
        const int one = lean && (round & 1);
        const uint32_t n = one ? 1 + any(JOBS) : 1, small = any(2);
        memset(out.contents, 0, HEAD); memset((uint8_t *)out.contents + HEAD, 0xee, 4 * ROOM); memset(should, 0xee, 4 * ROOM);
        uint32_t at = 0, spent = 0, less = 0, most = 0, cost[RECORDS], *to[RECORDS], walked = 0;
        const struct clamp_job *of[RECORDS];
        for (uint32_t i = 0; i < n; i++) {
            const uint32_t kind = any(6), records = one ? 1 : 1 + any(RECORDS), words = kind >= 4 ? 8 : 5;
            const uint32_t given = any(3) ? any(records + 3) : 0xffffffff, counted = any(3) == 0;
            const u64 c[9] = { kind, 0, 0, 0, 0, 0, 0, 0, any(5) };
            const uint32_t vertices = kind >= 4 ? 3 * any(40) : kind == 0 ? any(2) : 0;
            ((uint32_t *)counts.contents)[i] = given;
            struct clamp_job *j = (struct clamp_job *)jobs.contents + i;
            *j = (struct clamp_job){ .in_gpu = in.gpuAddress + (u64)i * RECORDS * 20, .count_gpu = counts.gpuAddress + 4 * i, .out_off = HEAD + 4 * at, .kind = kind, .stride = 20,
                .records = records, .counted = counted, .widest = any(2) ? 65535 : 115200, .vertices = vertices, .least = wp_least_of(c) };
            const uint32_t want = !on || kind == 2 || kind == 3 ? 0 : kind >= 4 ? 3 : fewest[c[8]];
            if (j->least != want) { printf("kind %u, primitive %llu: at least %u, not %u\n", kind, c[8], j->least, want); return 1; }
            for (uint32_t r = 0; r < records; r++, at += words) {
                uint32_t *a = (uint32_t *)((uint8_t *)in.contents + (u64)i * RECORDS * 20) + 5 * r, *d = should + at;
                for (int k = 0; k < 5; k++) a[k] = small ? any(9) : told_number();
                const uint32_t x = one ? i : r;
                to[x] = d; of[x] = j; cost[x] = 0;
                if (r >= (counted ? given : records)) memset(d, 0, 4 * words);
                else {
                    cost[x] = looked_at(a, d, j);
                    if (j->least && a[0] < j->least && a[1]) { less++; if (a[1] > most) most = a[1]; }
                }
                walked = x + 1;
                seen++;
            }
        }
        // The budget. `clamp_batch`: 64 records at a time, and nothing more runs behind the first that is over. `clamp_ones`:
        // only those that are over are left out.
        const uint32_t part = one ? 32 : 64;
        for (uint32_t group = 0; group < walked; group += part) {
            uint32_t left = (1u << 27) - least_of_two(spent, 1u << 27);
            for (uint32_t i = group; i < group + part && i < walked; i++) {
                if (cost[i] <= left) { left -= cost[i]; spent += cost[i]; continue; }
                if (!one) left = 0;
                cut++;
                left_out(to[i], of[i]);
            }
        }
        empty += less;
        id<MTLCommandBuffer> cb = [q commandBuffer];
        id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
        [e setComputePipelineState:pipe[one]];
        [e setBuffer:jobs offset:0 atIndex:0]; [e setBuffer:out offset:0 atIndex:1]; [e setBuffer:out offset:0 atIndex:2];
        [e useResource:in usage:MTLResourceUsageRead]; [e useResource:counts usage:MTLResourceUsageRead];
        if (one) [e dispatchThreads:MTLSizeMake(n, 1, 1) threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
        else [e dispatchThreadgroups:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
        [e endEncoding]; [cb commit]; [cb waitUntilCompleted];
        if (cb.error) { printf("the GPU reported an error: %s\n", cb.error.localizedDescription.UTF8String); return 1; }
        const uint32_t *head = out.contents, *is = head + HEAD / 4;
        for (uint32_t k = 0; k < at; k++) if (is[k] != should[k]) { printf("%s, round %d: word %u of the records is %u, not %u\n", one ? "clamp_ones" : "clamp_batch", round, k, is[k], should[k]); return 1; }
        if (head[0] != spent || head[1] != less || head[2] != most || head[3]) {
            printf("%s, round %d: the first bytes say %u %u %u %u, not %u %u %u 0\n", one ? "clamp_ones" : "clamp_batch", round, head[0], head[1], head[2], head[3], spent, less, most); return 1; }
    }
    printf("%ld records as they should be, %ld with instances and without a whole primitive, %ld left out for the budget%s\n", seen, empty, cut, lean ? "" : "; clamp_ones not looked at (SIMD groups that are not of 32)");
    free(should);
    if (!cut || (on ? !empty : empty != 0)) { printf("the records were not of every kind\n"); return 1; }
    }
    return 0;
}
TEST
} > "$tmp/t.m"
grep -q 'kernel void clamp_batch' "$tmp/t.m" && grep -q 'kernel void clamp_ones' "$tmp/t.m" && grep -q 'uint32_t out_off' "$tmp/t.m" || { echo "FAIL: the bridge's parts were not found"; exit 1; }
/usr/bin/clang -O2 -fobjc-arc -Wall -Werror -mmacosx-version-min=15.0 -o "$tmp/t" "$tmp/t.m" -framework Foundation -framework Metal
unset VICTORY_METAL_WHOLE_PRIMITIVES
"$tmp/t" off "${1:-3000}" 2> "$tmp/said"
test ! -s "$tmp/said" || { cat "$tmp/said" >&2; exit 1; }
VICTORY_METAL_WHOLE_PRIMITIVES=1 "$tmp/t" on "${1:-3000}" 2> "$tmp/said"
grep -q 'VICTORY_METAL_WHOLE_PRIMITIVES=1: a draw without a whole primitive runs nothing' "$tmp/said"
echo "whole-primitives: ok"
