// The menu over the game: how it looks (the ZverDVD app's colours and font, tools/macos/zverdvd: Look.swift, Sunset.swift).
// Drawn by the processor into a picture of the window's size, once for each change of what it says; nothing here asks the
// game, Metal or the environment. The same code draws it for the game and for the stand (tools/macos/tests/menu-look.sh).
// What it says comes as lines of UTF-8, a letter and fields with tabs between:
//   P name on        a page's tab; on: 1 for the one shown
//   R label kind value part when at
//                    a row. kind: s a switch (part 0 or 1), c one of several, b a bar (part 0 to 1); value: its words;
//                    when: n at once, l from the next start; at: 1 for the row the cursor is on
//   A text           what the row is for, a line each (two at most)
//   W when text back when it takes effect, in words; back: what a reset gives, empty where the value is that already
//   H key words      a key and what it does, for the foot
//   S                alone, first: the small panel, low in the window, for a value whose effect is to be seen: the row at the
//                    cursor and the foot; the other lines are passed over
// Lengths are in units: 1280 x 720 of them fit the window, and a unit is a whole number of half pixels.
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <Foundation/Foundation.h>

enum { MENU_W = 820, MENU_HEAD = 88, MENU_TABS = 50, MENU_ROW = 36, MENU_ROWS = 7, MENU_ABOUT = 84, MENU_FOOT = 40, MENU_EDGE = 6,
       MENU_H = MENU_HEAD + MENU_TABS + MENU_ROW * MENU_ROWS + 20 + MENU_ABOUT + MENU_FOOT + 2 * MENU_EDGE };
enum { MENU_SMALL_H = 88 };
static int menu_small(const char *says) { return says[0] == 'S' && says[1] == '\n'; }
struct menu_pen { CGContextRef g; double u; };
static void menu_fill(const struct menu_pen *p, double x, double y, double w, double h, uint32_t c)
{
    CGContextSetRGBFillColor(p->g, (c >> 16 & 255) / 255.0, (c >> 8 & 255) / 255.0, (c & 255) / 255.0, 1);
    const double u = p->u, l = round(x * u), t = round(y * u);
    CGContextFillRect(p->g, CGRectMake(l, t, round((x + w) * u) - l, round((y + h) * u) - t));
}
// A rectangle whose corners go in two steps of `s`.
static void menu_step(const struct menu_pen *p, double x, double y, double w, double h, double s, uint32_t c)
{
    menu_fill(p, x + 2 * s, y, w - 4 * s, h, c);
    menu_fill(p, x + s, y + s, w - 2 * s, h - 2 * s, c);
    menu_fill(p, x, y + 2 * s, w, h - 4 * s, c);
}
static const uint32_t menu_sunset[4] = { 0xffd07a, 0xffb070, 0xff8f78, 0xff6f96 };
// A key: a dark outline, a light edge above, a shade below; lit in the four bands of the sunset.
static void menu_key(const struct menu_pen *p, double x, double y, double w, double h, int lit)
{
    menu_step(p, x, y, w, h, 2, 0x120a2a);
    menu_step(p, x + 2, y + 2, w - 4, h - 4, 2, lit ? 0xb83a78 : 0x1b1142);
    if (lit) {
        const double at[5] = { 0, 0.22, 0.46, 0.72, 1 }, in = h - 8;
        for (int i = 0; i < 4; i++) menu_fill(p, x + (i ? 2 : 4), y + 2 + in * at[i], w - (i ? 4 : 8), in * (at[i + 1] - at[i]), menu_sunset[i]);
        menu_fill(p, x + 4, y + 2, w - 8, 2, 0xfff0c0);
    } else {
        menu_step(p, x + 2, y + 2, w - 4, h - 8, 2, 0x2a1c5c);
        menu_fill(p, x + 4, y + 2, w - 8, 2, 0x5a3f98);
    }
}
// Words in Menlo (macOS's own) with the left end, middle or right end at `x` and the capitals' middle at `y`; how wide they are.
enum { MENU_LEFT, MENU_MID, MENU_RIGHT };
static double menu_words(const struct menu_pen *p, NSString *text, double x, double y, double size, int bold, double apart, uint32_t c, int from)
{
    if (!text.length) return 0;
    CTFontRef font = CTFontCreateWithName(bold ? CFSTR("Menlo-Bold") : CFSTR("Menlo-Regular"), size * p->u, NULL);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    const CGFloat rgba[4] = { (c >> 16 & 255) / 255.0, (c >> 8 & 255) / 255.0, (c & 255) / 255.0, 1 };
    CGColorRef color = CGColorCreate(space, rgba);
    NSAttributedString *s = [[NSAttributedString alloc] initWithString:text attributes:@{ (id)kCTFontAttributeName: (__bridge id)font,
        (id)kCTForegroundColorAttributeName: (__bridge id)color, (id)kCTKernAttributeName: @(apart * p->u) }];
    CTLineRef line = CTLineCreateWithAttributedString((CFAttributedStringRef)s);
    const double wide = CTLineGetTypographicBounds(line, NULL, NULL, NULL) / p->u - apart, cap = CTFontGetCapHeight(font);
    const double left = from == MENU_MID ? x - wide / 2 : from == MENU_RIGHT ? x - wide : x;
    CGContextSaveGState(p->g); // (the picture's rows go down, a font's up)
    CGContextTranslateCTM(p->g, round(left * p->u), round(y * p->u + cap / 2));
    CGContextScaleCTM(p->g, 1, -1);
    CGContextSetTextPosition(p->g, 0, 0);
    CTLineDraw(line, p->g);
    CGContextRestoreGState(p->g);
    CFRelease(line); CGColorRelease(color); CGColorSpaceRelease(space); CFRelease(font);
    return wide;
}
// A key named by a sign (an arrow, the erase key) and not by letters: drawn larger, being small in the font.
static int menu_sign(NSString *key) { return key.length && [key characterAtIndex:0] > 0x2000; }
// The head: an evening sky in dots of 4, a low sun with the claws' three marks through it, and the sea before it.
static void menu_sky(const struct menu_pen *p, double x0, double y0, double w, double h)
{
    static const uint32_t skies[7] = { 0x1a1238, 0x2b1a55, 0x4a2370, 0x7a2f80, 0xb03c80, 0xdc4f74, 0xf5705e };
    static const int mix[16] = { 0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5 };
    const int d = 4, nx = (int)(w / d), ny = (int)(h / d), sea = ny - 4, sx = nx - 32, sy = sea - 5, r = 12;
    for (int y = 0; y < ny; y++)
        for (int x = 0; x < nx; x++) {
            // (Dark on the left, behind the name, and lighter towards the sun.)
            const double v = (double)y / ny * 4.6 + 2.2 * (double)x / nx - 0.6 + (mix[y % 4 * 4 + x % 4] / 16.0 - 0.5) * 0.7;
            uint32_t c = skies[v < 0 ? 0 : v > 6 ? 6 : (int)v];
            const int dx = x - sx, dy = y - sy;
            const double claw = (dx + dy * 0.42);
            if (y < sea && dx * dx + dy * dy <= r * r && !(fabs(claw + 5) < 0.8 || fabs(claw) < 0.8 || fabs(claw - 5) < 0.8))
                c = dy < -5 ? 0xfff0a0 : dy < 0 ? 0xffd65a : 0xffa848;
            if (y >= sea) c = (abs(dx) < 11 - (y - sea) * 2 + (y * 5) % 4 && (y + x / 3) % 2) ? 0xffa848 : y == sea ? 0x7a2f80 : 0x2b1a55;
            menu_fill(p, x0 + x * d, y0 + y * d, d, d, c);
        }
}
// Where the panel lies in a window of `w` x `h` pixels (from its lower left corner), and pixels a unit.
static CGRect menu_place(double w, double h, int small, double *unit)
{
    double u = floor(fmin(w / 1280, h / 720) * 2) / 2;
    if (u < 1) u = fmin(1, fmin(w / (MENU_W + 16), h / (MENU_H + 16)));
    *unit = u;
    if (small) return CGRectMake(floor((w - MENU_W * u) / 2), floor(20 * u), MENU_W * u, MENU_SMALL_H * u);
    return CGRectMake(floor((w - MENU_W * u) / 2), floor((h - MENU_H * u) / 2), MENU_W * u, MENU_H * u);
}
// A row's name, its value between arrows where the cursor is, and the mark of one that waits for the next start.
static void menu_row(const struct menu_pen *p, NSArray<NSString *> *f, double y)
{
    const double mid = y + MENU_ROW / 2 - 1, part = f[4].doubleValue;
    const int on = f[6].intValue == 1, later = [f[5] isEqualToString:@"l"];
    if (on) menu_key(p, 20, y - 1, MENU_W - 40, MENU_ROW, 1);
    else for (double x = 26; x < MENU_W - 26; x += 6) menu_fill(p, x, y + MENU_ROW - 2, 2, 2, 0x43307a);
    menu_words(p, f[1], 36, mid, 15, on, 0, on ? 0x2a0f3f : 0xf7ecff, MENU_LEFT);
    // The value, between arrows where the cursor is.
    const double vx = 470, vw = 230; const uint32_t ink = on ? 0x2a0f3f : 0x8ff0fa;
    if (on) { menu_words(p, @"◀", vx - 2, mid, 12, 0, 0, 0x4a1d48, MENU_MID); menu_words(p, @"▶", vx + vw + 2, mid, 12, 0, 0, 0x4a1d48, MENU_MID); }
    if ([f[2] isEqualToString:@"b"]) {
        const int all = 14, lit = (int)round(part * all);
        for (int i = 0; i < all; i++) menu_fill(p, vx + 14 + i * 9, mid - 6, 7, 12, i < lit ? (on ? 0x4a1d48 : i > 10 ? 0xff7fa8 : i > 6 ? 0xffb070 : 0x6fe3f2) : on ? 0xd8607e : 0x2a1c5c);
        menu_words(p, f[3], vx + vw - 14, mid, 14, 1, 0, ink, MENU_RIGHT);
    } else if ([f[2] isEqualToString:@"s"]) {
        const int up = part > 0.5; const double sx = vx + 14;
        menu_step(p, sx, mid - 9, 40, 18, 2, 0x120a2a);
        menu_fill(p, sx + (up ? 21 : 3), mid - 6, 16, 12, up ? 0x6fe3f2 : 0x8d7bb8);
        menu_words(p, f[3], sx + 54, mid, 14, up, 0, on ? 0x2a0f3f : up ? 0x8ff0fa : 0xa493c9, MENU_LEFT);
    } else menu_words(p, f[3], vx + vw / 2, mid, 14, 1, 0, ink, MENU_MID);
    // A row that waits for the next start has a mark; its words are below.
    if (later) menu_words(p, @"↻", MENU_W - 46, mid, 16, 1, 0, on ? 0x4a1d48 : 0xffb070, MENU_MID);
}
// Draws the menu into `g`, `MENU_W` x `MENU_H` units of `u` pixels (`MENU_SMALL_H` high for the small panel) with its first
// row on top; outside the corners it is clear.
static void menu_draw(CGContextRef g, double u, const char *says)
{
    const int small = menu_small(says);
    const double high = small ? MENU_SMALL_H : MENU_H;
    CGContextTranslateCTM(g, 0, round(high * u)); CGContextScaleCTM(g, 1, -1); // (from here on y goes down)
    const struct menu_pen pen = { g, u }, *p = &pen;
    const double in = MENU_EDGE, wide = MENU_W - 2 * MENU_EDGE;
    CGContextClearRect(g, CGRectMake(0, 0, round(MENU_W * u), round(high * u)));
    menu_step(p, 0, 0, MENU_W, high, 3, 0x120a2a);
    menu_step(p, 3, 3, MENU_W - 6, high - 6, 3, 0x5a3f98);
    menu_fill(p, in, in, wide, high - 2 * in, 0x1a1240);
    NSArray<NSString *> *const all = [@(says) componentsSeparatedByString:@"\n"];
    if (small) {
        double foot = 26;
        for (NSString *said in all) {
            NSArray<NSString *> *f = [said componentsSeparatedByString:@"\t"];
            if ([f[0] isEqualToString:@"R"] && f.count >= 7 && f[6].intValue == 1) menu_row(p, f, 14);
            else if ([f[0] isEqualToString:@"H"] && f.count >= 3) {
                foot += menu_words(p, f[1], foot, 67, menu_sign(f[1]) ? 16 : 12.5, 1, 0, 0xffd9a8, MENU_LEFT) + 7;
                foot += menu_words(p, f[2], foot, 67, 12.5, 0, 0, 0xa493c9, MENU_LEFT) + 20;
            }
        }
        return;
    }
    menu_sky(p, in, in, wide, MENU_HEAD);
    menu_words(p, @"ZVERDVD", 33, in + 47, 34, 1, 9, 0xff7fa8, MENU_LEFT);
    menu_words(p, @"ZVERDVD", 30, in + 44, 34, 1, 9, 0xfff0c0, MENU_LEFT);
    menu_fill(p, in, in + MENU_HEAD, wide, 2, 0xffb070);

    const double tabs = in + MENU_HEAD + 10, rows = in + MENU_HEAD + MENU_TABS + 12, about = rows + MENU_ROW * MENU_ROWS + 8;
    double tab = 24; int row = 0, line = 0; double foot = 26;
    menu_step(p, 20, about, MENU_W - 40, MENU_ABOUT - 8, 2, 0x4a3585);
    menu_step(p, 22, about + 2, MENU_W - 44, MENU_ABOUT - 12, 2, 0x1d1347);
    for (NSString *said in all) {
        NSArray<NSString *> *f = [said componentsSeparatedByString:@"\t"];
        const unichar kind = f[0].length ? [f[0] characterAtIndex:0] : 0;
        if (kind == 'P' && f.count >= 3) {
            const double w = f[1].length * 8.45 + 34; const int on = f[2].intValue == 1;
            menu_key(p, tab, tabs, w, 34, on);
            menu_words(p, f[1], tab + w / 2, tabs + 15, 14, on, 0, on ? 0x2a0f3f : 0xc3b2e4, MENU_MID);
            tab += w + 8;
        } else if (kind == 'R' && f.count >= 7 && row < MENU_ROWS) {
            menu_row(p, f, rows + row++ * MENU_ROW);
        } else if (kind == 'A' && f.count >= 2 && line < 2) {
            menu_words(p, f[1], 36, about + 18 + line++ * 19, 13, 0, 0, 0xc3b2e4, MENU_LEFT);
        } else if (kind == 'W' && f.count >= 3) {
            const int later = [f[1] isEqualToString:@"l"];
            if (later) menu_words(p, @"↻", 42, about + 60, 14, 1, 0, 0xffb070, MENU_MID);
            else menu_fill(p, 37, about + 55, 8, 8, 0x6fe3f2);
            menu_words(p, f[2], 54, about + 59, 13, 1, 0, later ? 0xffb070 : 0x6fe3f2, MENU_LEFT);
            if (f.count >= 4) menu_words(p, f[3], MENU_W - 36, about + 59, 13, 0, 0, 0xffd9a8, MENU_RIGHT);
        } else if (kind == 'H' && f.count >= 3) {
            const double y = about + MENU_ABOUT + 14;
            foot += menu_words(p, f[1], foot, y, menu_sign(f[1]) ? 16 : 12.5, 1, 0, 0xffd9a8, MENU_LEFT) + 7;
            foot += menu_words(p, f[2], foot, y, 12.5, 0, 0, 0xa493c9, MENU_LEFT) + 20;
        }
    }
}
