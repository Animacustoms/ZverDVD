#!/bin/sh
# The pre-build and the folders macOS leaves of each archive it packs (tools/macos/metal-bridge.sh, "archiver's folders"): the
# only one that came between the archive's first add and its save goes, and nothing else: none where there came two or none (another
# program's before ours or behind it), no other's that came later, none written earlier, no other name, no link and nothing behind one. In made-up folders; no Metal, Wine or game.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/archiver-folders.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
sed -n "/^\/\/ archiver's folders: begin/,/^\/\/ archiver's folders: end/p" "$here/metal-bridge.sh" > "$tmp/bridge-part.h"
grep -q 'static int arc_scratch_remove' "$tmp/bridge-part.h" || { echo "FAIL: the bridge's part was not found"; exit 1; }
cat > "$tmp/test.m" <<'M'
#import <Foundation/Foundation.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>
#include "bridge-part.h"
static int failed;
static NSString *root;
static void check(int ok, const char *what) { if (!ok) { printf("FAIL: %s\n", what); failed = 1; } }
static NSString *in(NSString *f) { return [root stringByAppendingPathComponent:f]; }
static int there(NSString *f) { struct stat st; return !lstat(in(f).fileSystemRepresentation, &st); }
static void folder(NSString *f, double written)
{
    NSString *sub = [in(f) stringByAppendingPathComponent:@"reflection"], *file = [sub stringByAppendingPathComponent:@"a.airr"];
    [[NSFileManager defaultManager] createDirectoryAtPath:sub withIntermediateDirectories:YES attributes:nil error:nil];
    check([@"x" writeToFile:file atomically:NO encoding:NSUTF8StringEncoding error:nil], "a file made");
    struct timeval t[2] = {{(time_t)written, 0}, {(time_t)written, 0}};
    utimes(file.fileSystemRepresentation, t);
}
int main(int c, char **v) { @autoreleasepool {
    (void)c;
    NSFileManager *m = [NSFileManager defaultManager];
    int n;
    root = @(v[1]);
    check(arc_scratch_now(in(@"none")).count == 0 && !arc_scratch_remove(in(@"none"), @"gpuarchiver-00000a", 0), "no root at all");
    folder(@"gpuarchiver-00000a", 5000); // there before the add
    NSSet *before = arc_scratch_now(root);
    check(before.count == 1, "what is there before");
    check(!arc_scratch_new(root, before, &n) && n == 0, "the segment made none");
    // (The review's case: no name was learnt, and then another program's comes, the only new one: it stays.)
    folder(@"gpuarchiver-0000ff", 2000);
    check(!arc_scratch_remove(root, nil, 1000) && there(@"gpuarchiver-0000ff") && there(@"gpuarchiver-00000a"), "with no name nothing goes");
    before = arc_scratch_now(root);
    folder(@"gpuarchiver-00000c", 2000); // ours
    folder(@"gpuarchiver-00000", 2000);  // no names of its
    folder(@"gpuarchiver-00000g", 2000);
    folder(@"else", 2000);
    NSString *ours = arc_scratch_new(root, before, &n);
    check(n == 1 && [ours isEqual:@"gpuarchiver-00000c"], "ours is the one the segment made");
    folder(@"gpuarchiver-00000b", 3000); // another program's, later
    check(!arc_scratch_remove(root, ours, 2500) && there(ours), "written before the add: stays");
    check(arc_scratch_remove(root, ours, 1000) && !there(ours), "ours goes");
    check(there(@"gpuarchiver-00000a") && there(@"gpuarchiver-00000b") && there(@"gpuarchiver-0000ff") && there(@"gpuarchiver-00000")
          && there(@"gpuarchiver-00000g") && there(@"else"), "and nothing else");
    check(!arc_scratch_remove(root, ours, 1000), "once");
    before = arc_scratch_now(root);
    folder(@"gpuarchiver-00000d", 2000);
    folder(@"gpuarchiver-00000e", 2000);
    check(!arc_scratch_new(root, before, &n) && n == 2, "two came: which is ours is not known");
    // Another program's comes behind the segment's first add and ahead of ours, which only the save makes: both stay.
    before = arc_scratch_now(root);
    folder(@"gpuarchiver-0000aa", 2000);
    folder(@"gpuarchiver-0000ab", 2001);
    NSString *none = arc_scratch_new(root, before, &n);
    check(!none && n == 2 && !arc_scratch_remove(root, none, 1000) && there(@"gpuarchiver-0000aa") && there(@"gpuarchiver-0000ab"), "another's came first: both stay");
    // The folder that was learnt is a link by now; one inside it leads out; the root itself is a link.
    [m removeItemAtPath:in(@"gpuarchiver-00000d") error:nil];
    symlink(in(@"else").fileSystemRepresentation, in(@"gpuarchiver-00000d").fileSystemRepresentation);
    check(!arc_scratch_remove(root, @"gpuarchiver-00000d", 1000) && there(@"gpuarchiver-00000d") && there(@"else/reflection/a.airr"), "a link stays, and what it leads to");
    symlink(in(@"else").fileSystemRepresentation, in(@"gpuarchiver-00000e/out").fileSystemRepresentation);
    check(arc_scratch_remove(root, @"gpuarchiver-00000e", 1000) && !there(@"gpuarchiver-00000e") && there(@"else/reflection/a.airr"), "a link inside goes, not what it leads to");
    NSString *linked = [root stringByAppendingString:@"-link"];
    symlink(root.fileSystemRepresentation, linked.fileSystemRepresentation);
    check(arc_scratch_now(linked).count == 0 && !arc_scratch_remove(linked, @"gpuarchiver-00000b", 1000) && there(@"gpuarchiver-00000b"), "a root that is a link is not gone into");
    for (NSString *f in @[@"else", @"../files", @"gpuarchiver-", @"gpuarchiver-00000g", @"gpuarchiver-0000/.", @""]) check(!arc_scratch_remove(root, f, 0), "a name that is none of its");
    check(there(@"else") && there(@"gpuarchiver-00000g"), "those stay");
    // (This program has no identifier: its place is one it shares, and is not named.)
    check(!arc_scratch_root(), "no place without an identifier");
    printf(failed ? "FAIL\n" : "ok\n");
    return failed;
} }
M
for a in ${ARCHS:-$(uname -m)}; do
    clang -arch "$a" -O1 -Wall -Werror -Wno-unused-function -mmacosx-version-min=15.0 -fobjc-arc -framework Foundation -o "$tmp/test-$a" "$tmp/test.m"
    mkdir "$tmp/files-$a"
    echo "== $a"; "$tmp/test-$a" "$tmp/files-$a"
done
