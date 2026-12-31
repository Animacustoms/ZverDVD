#!/bin/sh
# Draws the menu (tools/macos/menu/draw.m, the game's own drawing) over a grey field into PNG files. No Wine, GPU or game.
#   sh tools/macos/tests/menu-look.sh OUTPUT_DIR [TEXT_FILE...]     (each file: the menu's lines; NAME.txt gives NAME-1280x720.png and so on)
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:?an output directory}; shift
tmp=$(mktemp -d "${TMPDIR:-/tmp}/menu-look.XXXXXX"); trap 'rm -rf "$tmp"' EXIT
mkdir -p "$out"
cat > "$tmp/stand.m" <<'M'
#import <ImageIO/ImageIO.h>
#include "draw.m"
int main(int n, char **a) { @autoreleasepool {
    const int w = atoi(a[3]), h = atoi(a[4]);
    NSString *says = [NSString stringWithContentsOfFile:@(a[1]) encoding:NSUTF8StringEncoding error:nil];
    if (n < 5 || !says) return 1;
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef field = CGBitmapContextCreate(NULL, w, h, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGContextSetRGBFillColor(field, 0.42, 0.42, 0.42, 1); CGContextFillRect(field, CGRectMake(0, 0, w, h));
    double u; const CGRect at = menu_place(w, h, menu_small(says.UTF8String), &u);
    CGContextRef g = CGBitmapContextCreate(NULL, (size_t)round(MENU_W * u), (size_t)round((menu_small(says.UTF8String) ? MENU_SMALL_H : MENU_H) * u), 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    NSDate *since = NSDate.date;
    menu_draw(g, u, says.UTF8String);
    printf("%s %dx%d: %.1f ms, a unit is %.1f pixels\n", a[2], w, h, -since.timeIntervalSinceNow * 1e3, u);
    CGImageRef menu = CGBitmapContextCreateImage(g);
    CGContextDrawImage(field, at, menu);
    CGImageRef all = CGBitmapContextCreateImage(field);
    CGImageDestinationRef to = CGImageDestinationCreateWithURL((CFURLRef)[NSURL fileURLWithPath:@(a[2])], CFSTR("public.png"), 1, NULL);
    CGImageDestinationAddImage(to, all, NULL);
    return !CGImageDestinationFinalize(to);
} }
M
/usr/bin/clang -fobjc-arc -Wall -I"$here/menu" -framework Foundation -framework CoreGraphics -framework CoreText -framework ImageIO -o "$tmp/stand" "$tmp/stand.m"
for text; do
    name=$(basename "$text" .txt)
    for size in 1280x720 1920x1080 3840x2160; do "$tmp/stand" "$text" "$out/$name-$size.png" "${size%x*}" "${size#*x}"; done
done
