#!/bin/sh
# VICTORY_METAL_ARCHIVE_THREADS (tools/macos/metal-bridge.sh): the archives opened by several threads are those one
# thread opens, in the same order; files that are no archive (empty, noise, cut short, a folder, a dead link) are told
# and left out, and the rest is there; a pipeline is found in what was opened, and one that is not there is missed.
# Needs a Metal device; no Wine or game. Opens nothing but files it made.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/archive-threads.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
sed -n '/^\/\/ archives opened: begin/,/^\/\/ archives opened: end/p' "$here/metal-bridge.sh" > "$tmp/bridge-part.h"
grep -q 'static void arc_open_all' "$tmp/bridge-part.h" || { echo "FAIL: the bridge's part was not found"; exit 1; }
cat > "$tmp/test.m" <<'M'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
typedef uint64_t u64;
static id<MTLDevice> device;
static const char *home_tilde(const char *text) { return text; } // (tilde.sh tests the bridge's)
static u64 now_ns(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static int refuse_after = 99; // threads that may start
static int own_thread(pthread_t *t, const pthread_attr_t *a, void *(*f)(void *), void *x) { return refuse_after-- > 0 ? pthread_create(t, a, f, x) : 35; }
#include "bridge-part.h"
enum { GOOD = 40 };
static int failed;
static void check(int ok, const char *what) { if (!ok) { printf("FAIL: %s\n", what); failed = 1; } }
static MTLComputePipelineDescriptor *program(int k)
{
    NSString *text = [NSString stringWithFormat:@"kernel void f(device uint *b [[buffer(0)]], uint i [[thread_position_in_grid]]) { b[i] = i * %d; }", k + 3];
    MTLComputePipelineDescriptor *d = [MTLComputePipelineDescriptor new];
    d.computeFunction = [[device newLibraryWithSource:text options:nil error:nil] newFunctionWithName:@"f"];
    return d;
}
static int found(NSArray *all, int k)
{
    MTLComputePipelineDescriptor *d = program(k);
    d.binaryArchives = all;
    return [device newComputePipelineStateWithDescriptor:d options:MTLPipelineOptionFailOnBinaryArchiveMiss reflection:nil error:nil] != nil;
}
int main(int c, char **v) { @autoreleasepool {
    (void)c;
    device = MTLCreateSystemDefaultDevice();
    if (!device) { printf("SKIP: no Metal device\n"); return 0; }
    NSFileManager *m = [NSFileManager defaultManager];
    NSString *root = @(v[1]);
    NSString *(^path)(NSString *) = ^(NSString *f) { return [root stringByAppendingPathComponent:f]; };
    for (int k = 0; k < GOOD; k++) {
        id<MTLBinaryArchive> a = [device newBinaryArchiveWithDescriptor:[MTLBinaryArchiveDescriptor new] error:nil];
        NSError *e = nil;
        check([a addComputePipelineFunctionsWithDescriptor:program(k) error:&e]
              && [a serializeToURL:[NSURL fileURLWithPath:path([NSString stringWithFormat:@"pipelines-%02d.metallib", k])] error:&e], "an archive made");
    }
    NSData *whole = [NSData dataWithContentsOfFile:path(@"pipelines-07.metallib")];
    NSMutableData *noise = [NSMutableData dataWithLength:50000];
    arc4random_buf(noise.mutableBytes, noise.length);
    [[NSData data] writeToFile:path(@"pipelines-03a.metallib") atomically:NO];
    [noise writeToFile:path(@"pipelines-11a.metallib") atomically:NO];
    [[whole subdataWithRange:NSMakeRange(0, whole.length / 2)] writeToFile:path(@"pipelines-19a.metallib") atomically:NO];
    [m createDirectoryAtPath:path(@"pipelines-25a.metallib") withIntermediateDirectories:NO attributes:nil error:nil];
    [m createSymbolicLinkAtPath:path(@"pipelines-31a.metallib") withDestinationPath:@"/nowhere" error:nil];
    NSArray *files = [[m contentsOfDirectoryAtPath:root error:nil] sortedArrayUsingSelector:@selector(compare:)];
    check(files.count == GOOD + 5, "the folder");
    const int threads[] = { 0, 1, 2, 4, 8, 16, 8 };
    int first = -1; u64 first_bytes = 0;
    for (int t = 0; t < 7; t++) for (int again = 0; again < 5; again++) @autoreleasepool {
        refuse_after = t == 6 ? again : 99; // the last: threads that do not start
        NSMutableArray *all = [NSMutableArray new]; int n = 0; u64 bytes = 0;
        arc_open_all(files, root, threads[t], all, &n, &bytes);
        if (first < 0) { first = n; first_bytes = bytes; printf("one thread opens %d of %lu files\n", n, (unsigned long)files.count); }
        check(n == first && (int)all.count == n && bytes == first_bytes, "as many as one thread opens");
        check(n >= GOOD && n < GOOD + 5, "all the good ones, and not all the others");
        if (again) continue;
        // Each good archive at its place among the good ones: its own program is in it, and in no other.
        if (n == GOOD) for (int k = 0; k < GOOD; k += 9) check(found(@[all[(NSUInteger)k]], k) && !found(@[all[(NSUInteger)k]], k + 1), "the files' order");
        else check(0, "the files' order was not looked at: a damaged file opened");
        check(found(all, 0) && found(all, GOOD - 1) && !found(all, GOOD + 5), "found where it is, missed where not");
    }
    NSMutableArray *none = [NSMutableArray new]; int n = 0; u64 bytes = 0;
    arc_open_all(@[], root, 8, none, &n, &bytes);
    check(n == 0 && none.count == 0, "an empty folder");
    struct { const char *value; int want; } const read[] = { { "8", 8 }, { "1", 1 }, { "0", 0 }, { "", 0 }, { "17", 0 }, { "-2", 0 }, { "many", 0 } };
    for (int i = 0; i < 7; i++) { setenv("VICTORY_METAL_ARCHIVE_THREADS", read[i].value, 1); check(arc_threads() == read[i].want, read[i].value); }
    unsetenv("VICTORY_METAL_ARCHIVE_THREADS"); check(arc_threads() == 0, "unset");
    printf(failed ? "FAIL\n" : "ok\n");
    return failed;
} }
M
for a in ${ARCHS:-$(uname -m)}; do
    mkdir "$tmp/files-$a"
    clang -arch "$a" -O1 -Wall -Werror -Wno-unused-function -mmacosx-version-min=15.0 -fobjc-arc -framework Foundation -framework Metal -o "$tmp/test-$a" "$tmp/test.m"
    echo "== $a"; "$tmp/test-$a" "$tmp/files-$a" 2> "$tmp/err-$a" || { sort "$tmp/err-$a" | uniq -c | head -12; exit 1; }
    sed 's/.*metal: //' "$tmp/err-$a" | grep 'not loaded' | sort | uniq -c
done
