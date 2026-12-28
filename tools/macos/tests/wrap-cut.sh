#!/bin/sh
# VICTORY_WATCH_SUBPAGES with VICTORY_METAL_WRITABLE_ALIAS (tools/macos/metal-bridge.sh, `alias_joined`): a block whose
# protection was cut into pieces of 4 KiB before its first wrap is taken by Metal, its memory is the one behind the title's
# address, and it is taken again however it is cut later. Without the switch the same block is refused: if it is not, macOS
# has changed and the switch's part is not needed. Runs as x86_64 (pages of 4 KiB, as under Rosetta).
# Needs a Metal device; no Wine or game.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/wrap-cut.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
sed -n '/^\/\/ alias of a range: begin/,/^\/\/ alias of a range: end/p' "$here/metal-bridge.sh" > "$tmp/bridge-part.h"
grep -q 'static u64 alias_joined' "$tmp/bridge-part.h" || { echo "FAIL: the bridge's part was not found"; exit 1; }
cat > "$tmp/test.m" <<'M'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
typedef uint64_t u64;
static _Atomic u64 wc_protect_failed;
#include "bridge-part.h"
enum { BLOCK = 65536, ALL = 16 * BLOCK, TIMES = 16 };
static id<MTLDevice> device;
// What happens before the first write cuts the block.
enum { NOTHING, READ, WRITTEN, WRAPPED, WAYS };
static const char *way_name[] = { "never touched", "read once", "written once", "wrapped once" };
static id<MTLBuffer> wrap(u64 at) { return [device newBufferWithBytesNoCopy:(void *)at length:BLOCK options:MTLResourceStorageModeShared | MTLResourceHazardTrackingModeUntracked deallocator:nil]; }
// As the write watch does: read-only, and page after page opened by its first write.
static void cut(char *b, int from, int step)
{
    mprotect(b, BLOCK, PROT_READ);
    for (int k = from; k < 16; k += step) { mprotect(b + k * 4096, 4096, PROT_READ | PROT_WRITE); b[k * 4096] = (char)(k + 1); }
}
static int taken(char *b, int from, int step, int shared) // `shared`: the block was taken before
{
    int lifts = 0;
    const u64 at = alias_joined((u64)b, BLOCK, &lifts);
    if (lifts != (subpages_on() && !shared)) { printf("FAIL: what was lifted is not said\n"); return 0; }
    id<MTLBuffer> w = wrap(at ? at : (u64)b);
    int ok = w != nil;
    for (int k = from; ok && k < 16; k += step) ok = ((volatile char *)w.contents)[k * 4096] == k + 1;
    if (ok) { mprotect(b, BLOCK, PROT_READ | PROT_WRITE); ((volatile char *)w.contents)[9] = 77; ok = ((volatile char *)b)[9] == 77; }
    w = nil;
    if (at) mach_vm_deallocate(mach_task_self(), at, BLOCK);
    return ok;
}
int main(void) { @autoreleasepool {
    device = MTLCreateSystemDefaultDevice();
    if (!device) { printf("SKIP: no Metal device\n"); return 0; }
    if (!writable_alias_on()) { printf("FAIL: the switch of the alias is not read\n"); return 1; }
    if (getpagesize() != 4096) { printf("SKIP: pages of %d bytes\n", getpagesize()); return 0; }
    int failed = 0;
    for (int way = 0; way < WAYS; way++) for (int step = 1; step <= 5; step += 2) {
        int first = 0, again = 0;
        for (int t = 0; t < TIMES; t++) @autoreleasepool {
            char *all = mmap(NULL, ALL + BLOCK, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
            if (all == MAP_FAILED) { printf("FAIL: no memory\n"); return 1; }
            char *b = (char *)(((uintptr_t)all + 6 * BLOCK - 1) & ~(uintptr_t)(BLOCK - 1));
            if (way == READ) (void)*(volatile char *)b;
            if (way == WRITTEN) b[1] = 1;
            if (way == WRAPPED) { const u64 a = writable_alias((u64)b, BLOCK); @autoreleasepool { if (!wrap(a)) printf("FAIL: a fresh block is refused\n"); } mach_vm_deallocate(mach_task_self(), a, BLOCK); }
            cut(b, 5, step);
            first += taken(b, 5, step, way == WRAPPED);
            cut(b, 1, 2);
            again += taken(b, 1, 2, way != NOTHING);
            munmap(all, ALL + BLOCK);
        }
        // (A block cut before anything touched it is refused either way, which the switch says.)
        const int want = way == WRAPPED || (subpages_on() && way != NOTHING) ? TIMES : 0;
        const int ok = first == want && again == want;
        printf("%s%s, every %d. page opened: taken %d and, cut again, %d of %d\n", ok ? "" : "FAIL: ", way_name[way], step, first, again, TIMES);
        failed |= !ok;
    }
    printf(failed ? "FAIL\n" : "ok\n");
    return failed;
} }
M
clang -arch x86_64 -O1 -Wall -Wextra -Werror -fobjc-arc -I "$tmp" -framework Foundation -framework Metal "$tmp/test.m" -o "$tmp/test"
for on in 0 1; do
    echo "VICTORY_WATCH_SUBPAGES=$on"
    VICTORY_WATCH_SUBPAGES=$on VICTORY_METAL_WRITABLE_ALIAS=1 "$tmp/test"
done
