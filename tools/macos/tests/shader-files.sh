#!/bin/sh
# Tests VICTORY_METAL_IR_MAPPED in tools/macos/metal-bridge.sh: converted shaders used in their files, without a copy in
# memory. Made-up files and a made-up Metal that only takes the bytes: no GPU, no Wine and no game.
# After HybridMac 1c0692c (tools/macos/tests/shader-file.sh, bobaknabe, GPL-3.0-or-later), changed.
#
# Usage: tools/macos/tests/shader-files.sh
#        tools/macos/tests/shader-files.sh metal <folder> [how many, 3000]   with Apple's Metal: libraries and functions of
#            the .ir files in <folder> (only read), once from copies and once in place; says what each way takes and what
#            Metal still holds. It opens the GPU and gives it no work. Never without these words.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
bridge="$here/metal-bridge.sh"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/forjavi-shader-files.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# Every library of a converted shader goes this way, and a file of the cache only gets its name once it is written.
test "$(grep -c 'newLibraryWithData:data' "$bridge")" = 2
test "$(grep -c '= sf_library(' "$bridge")" = 2
grep -q 'if (\[out_blob writeToFile:tmp atomically:NO\]) {' "$bridge"
grep -q 'rename(tmp.UTF8String, file_path.UTF8String);' "$bridge"
if grep -n 'writeToFile:file_path' "$bridge"; then echo "shader-files: this writes into a file that may be mapped" >&2; exit 1; fi

{
cat <<'TEST'
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <libproc.h>
#include <mach/mach.h>
#include <stdatomic.h>
#include <time.h>
#include <unistd.h>
typedef unsigned long long u64;
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "shader-files: line %d: %s\n", __LINE__, #x); exit(1); } } while (0)
TEST
sed -n '/^\/\/ shaders in their files: begin/,/^\/\/ shaders in their files: end/p' "$bridge"
cat <<'TEST'
static double footprint(void) // MB, what macOS counts as this program's own
{
    task_vm_info_data_t v;
    mach_msg_type_number_t n = TASK_VM_INFO_COUNT;
    CHECK(!task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&v, &n));
    return v.phys_footprint / 1e6;
}
static const void *place(dispatch_data_t d)
{
    __block const void *at = NULL;
    dispatch_data_apply(d, ^bool(dispatch_data_t r, size_t o, const void *b, size_t n) { CHECK(!at); at = b; return true; });
    return at;
}
static int in_file(const void *p, const char *end) // whether these pages are those of a file whose name ends so
{
    char name[4096] = "";
    const int n = proc_regionfilename(getpid(), (u64)p, name, sizeof name - 1);
    const size_t l = strlen(end);
    return n > 0 && (size_t)n >= l && !memcmp(name + n - l, end, l);
}
static NSData *made_up(size_t n, int seed)
{
    NSMutableData *d = [NSMutableData dataWithLength:n];
    for (size_t i = 0; i < n; i++) ((uint8_t *)d.mutableBytes)[i] = (uint8_t)(i * 31 % 251 + seed);
    return d;
}
static void let_go(void) // (Metal's side lets go on another thread)
{
    for (int i = 0; i < 500 && atomic_load(&sf_held); i++) usleep(10000);
    CHECK(!atomic_load(&sf_held) && !atomic_load(&sf_held_bytes));
}

static void with_metal(NSString *folder, int most)
{
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    CHECK(device);
    NSMutableArray *kept = [NSMutableArray new];
    int n = 0, functions = 0;
    unsigned long sum = 5381;
    u64 size = 0;
    const double before = footprint();
    const u64 from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    for (NSString *name in [[[NSFileManager defaultManager] contentsOfDirectoryAtPath:folder error:NULL] sortedArrayUsingSelector:@selector(compare:)]) @autoreleasepool {
        if (n >= most) break;
        if (![name hasSuffix:@".ir"]) continue;
        NSData *blob = sf_read([folder stringByAppendingPathComponent:name]);
        uint32_t h[4];
        if (blob.length < 16) continue;
        memcpy(h, blob.bytes, 16);
        if ((size_t)16 + h[1] + h[2] + h[3] != blob.length) continue;
        NSString *entry = [[NSString alloc] initWithBytes:(const char *)blob.bytes + 16 length:h[1] encoding:NSUTF8StringEncoding];
        __block NSError *e = nil;
        id<MTLLibrary> lib = sf_library(blob, (size_t)16 + h[1] + h[2], h[3], ^id(dispatch_data_t data) { return [device newLibraryWithData:data error:&e]; });
        if (!lib) { fprintf(stderr, "%s: %s\n", name.UTF8String, e.localizedDescription.UTF8String); exit(1); }
        for (NSString *f in lib.functionNames) for (const char *c = f.UTF8String; *c; c++) sum = sum * 33 + (unsigned char)*c;
        id<MTLFunction> f = [lib newFunctionWithName:entry];
        if (f) { functions++; sum = sum * 33 + f.functionType; [kept addObject:f]; }
        [kept addObject:lib]; // (as the bridge does: ir_cache keeps every library)
        size += h[3];
        n++;
    }
    const double ms = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6;
    sleep(1);
    printf("%d libraries, %d functions, names %lx\n", n, functions, sum);
    fprintf(stderr, "%s: %.0f MB of shaders, the program takes %.0f MB more, %.0f ms; Metal still holds %lld of them (%.0f MB)\n", atomic_load(&sf_mapped) ? "in their files" : "copied",
            size / 1e6, footprint() - before, ms, atomic_load(&sf_held), atomic_load(&sf_held_bytes) / 1e6);
}

int main(int argc, char **argv)
{
    @autoreleasepool {
    NSString *folder = @(argv[1]);
    sf_start(folder);
    if (argc > 2) { with_metal(folder, atoi(argv[2])); return 0; }
    const char *e = getenv("VICTORY_METAL_IR_MAPPED");
    const int mapped = e && !strcmp(e, "1");
    CHECK(atomic_load(&sf_mapped) == mapped);
    NSString *one = [folder stringByAppendingPathComponent:@"one.ir"], *new = [folder stringByAppendingPathComponent:@"new.ir"];
    CHECK(!sf_read(@"/nowhere/at all.ir").length);
    // Small and large files, and a library that begins at any address.
    for (NSNumber *size in @[@1, @77, @16383, @16384, @16385, @700001]) for (size_t at = 0; at < 18; at += size.intValue > 20 ? 1 : 20) {
        dispatch_data_t taken;
        NSData *want = made_up(size.unsignedLongValue, 1);
        const size_t len = want.length - at;
        @autoreleasepool {
            CHECK([want writeToFile:one atomically:NO]);
            __block dispatch_data_t given;
            id got = sf_library(sf_read(one), at, len, ^id(dispatch_data_t data) { given = data; return @"library"; });
            CHECK([got isEqual:@"library"] && dispatch_data_get_size(given) == len);
            taken = given;
        }
        CHECK(atomic_load(&sf_held) == mapped && atomic_load(&sf_held_bytes) == (mapped ? (long long)len : 0));
        CHECK(in_file(place(taken), "/one.ir") == mapped);
        // Another file takes its name, and that one is deleted: what Metal has stays what it was.
        CHECK([made_up(want.length, 9) writeToFile:new atomically:NO]);
        CHECK(!rename(new.UTF8String, one.UTF8String));
        CHECK(!memcmp(place(taken), (const char *)want.bytes + at, len));
        unlink(one.UTF8String);
        CHECK(!memcmp(place(taken), (const char *)want.bytes + at, len));
        taken = nil;
        let_go();
    }
    // Bytes that are in memory anyway (a shader converted just now) are not copied either, and stay as long.
    @autoreleasepool {
        __block dispatch_data_t given;
        const void *from;
        __weak NSData *gone;
        @autoreleasepool {
            NSData *bytes = made_up(5000, 3);
            from = bytes.bytes, gone = bytes;
            sf_library(bytes, 0, bytes.length, ^id(dispatch_data_t data) { given = data; return @1; });
        }
        CHECK((place(given) == from) == mapped && (gone != nil) == mapped);
        CHECK(((const uint8_t *)place(given))[1] == 34);
        given = nil;
        let_go();
        for (int i = 0; i < 500 && gone; i++) usleep(10000);
        CHECK(!gone);
    }
    // What it is for: a session holds thousands of them.
    enum { MANY = 4000, SIZE = 23000 };
    CHECK([made_up(SIZE, 5) writeToFile:one atomically:NO]);
    NSMutableArray *kept = [NSMutableArray new];
    const double before = footprint();
    unsigned long sum = 0;
    for (int i = 0; i < MANY; i++) @autoreleasepool {
        sf_library(sf_read(one), 13, SIZE - 13, ^id(dispatch_data_t data) { [kept addObject:data]; return data; });
        for (int k = 0; k < SIZE - 13; k += 4096) sum += ((const uint8_t *)place(kept.lastObject))[k];
    }
    const double took = footprint() - before;
    printf("%d shaders of 23 KB, %s: %.0f MB of the program's own memory\n", MANY, mapped ? "in their files" : "copied", took);
    CHECK(sum && (mapped ? took < 20 : took > 60));
    [kept removeAllObjects];
    let_go();
    // Metal refuses one, but not as a copy: from then on all are copied, and the log says so once.
    if (mapped) for (int i = 0; i < 3; i++) @autoreleasepool {
        __block int asked = 0;
        id got = sf_library(sf_read(one), 13, SIZE - 13, ^id(dispatch_data_t data) { asked++; return in_file(place(data), "/one.ir") ? nil : @"library"; });
        CHECK([got isEqual:@"library"] && asked == (i ? 1 : 2) && !atomic_load(&sf_mapped));
    }
    // One that is broken stays broken, both ways.
    CHECK(!sf_library(made_up(100, 1), 0, 100, ^id(dispatch_data_t data) { return nil; }));
    if (mapped) { atomic_store(&sf_mapped, 1); CHECK(!sf_library(made_up(100, 1), 0, 100, ^id(dispatch_data_t data) { return nil; }) && atomic_load(&sf_mapped)); }
    let_go();
    }
    return 0;
}
TEST
} > "$tmp/t.m"
/usr/bin/clang -O2 -fobjc-arc -Wall -Werror -mmacosx-version-min=15.0 -o "$tmp/t" "$tmp/t.m" -framework Foundation -framework Metal

if [ "${1:-}" = metal ]; then
    test -d "${2:-}" || { echo "usage: $0 metal <folder> [how many]" >&2; exit 2; }
    copied=$("$tmp/t" "$2" "${3:-3000}")
    placed=$(VICTORY_METAL_IR_MAPPED=1 "$tmp/t" "$2" "${3:-3000}")
    test "$copied" = "$placed" || { echo "shader-files: not the same: $copied, and $placed" >&2; exit 1; }
    echo "the same both ways: $placed"
    exit
fi
unset VICTORY_METAL_IR_MAPPED
mkdir "$tmp/ir"
for value in "" 0 on 2; do
    VICTORY_METAL_IR_MAPPED=$value "$tmp/t" "$tmp/ir" 2> "$tmp/said" || { cat "$tmp/said" >&2; exit 1; }
    test ! -s "$tmp/said" # (without the switch the log is as it was)
done
VICTORY_METAL_IR_MAPPED=1 "$tmp/t" "$tmp/ir" 2> "$tmp/said" || { cat "$tmp/said" >&2; exit 1; }
test "$(grep -c 'VICTORY_METAL_IR_MAPPED=1: converted shaders are used in their files' "$tmp/said")" = 1
test "$(grep -c 'given to Metal without a copy so far, and it still holds' "$tmp/said")" = 1 # (once a minute at most)
test "$(grep -c 'takes a converted shader only as a copy' "$tmp/said")" = 1
echo "shader-files: ok"
