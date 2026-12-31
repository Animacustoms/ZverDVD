#!/bin/sh
# The frame generator's refresh and its limit (tools/macos/metal-bridge.sh, "framegen screen" and "framegen limit"), by the
# bridge's own functions: VICTORY_FRAMEGEN_SCREEN, VICTORY_FRAMEGEN_LEAST. No Wine, GPU or game; the displays of this Mac
# are only asked for their rates. What the window's move sets going is not in it.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/framegen-screen.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
for part in screen limit; do
    sed -n "/^\/\/ framegen $part: begin/,/^\/\/ framegen $part: end/p" "$here/metal-bridge.sh"
done > "$tmp/bridge-part.h"
# The hold, whose steps the refresh gives.
sed -n '/^static u64 fg_hold_steps(/,/^}/p; /^static double fg_hold(double dt, double step, double share)$/,/^}/p; /^static double fg_grid_next(/,/^}/p; /^static int fg_grid_fine(/p' "$here/metal-bridge.sh" >> "$tmp/bridge-part.h"
# And the frame time the limit is held against: smoothed, as the bridge does it.
sed -n '/^static u64 fg_last;$/p; /^static double fg_dt = /p; /^static double fg_dt_pace = /p; /^static double fg_mid3(/p; /^static void fg_tick(void)$/,/^}/p' "$here/metal-bridge.sh" >> "$tmp/bridge-part.h"
for name in fg_refresh_set fg_short_of fg_hold_steps fg_grid_next fg_tick; do
    grep -q "^static .*$name(" "$tmp/bridge-part.h" || { echo "FAIL: the bridge's $name was not found"; exit 1; }
done
cat > "$tmp/test.c" <<'C'
#include <CoreGraphics/CoreGraphics.h>
#include <math.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
typedef unsigned long long u64;
static u64 clock_is = 1;
static u64 now_ns(void) { return clock_is; }
#pragma clang diagnostic ignored "-Wunused-function"
#include "bridge-part.h"

static int failed;
static void near(const char *what, double got, double want)
{
    if (fabs(got - want) < 1e-6) return;
    printf("FAIL: %s: %.6f, expected %.6f\n", what, got, want);
    failed = 1;
}
static void is(const char *what, long got, long want)
{
    if (got == want) return;
    printf("FAIL: %s: %ld, expected %ld\n", what, got, want);
    failed = 1;
}
// Frames of `ms`, one after another, with n refreshes for the limit: how often the generator is turned on or off, and
// whether it is on at the end.
static int turns(double n, double hz, const double *ms, int count, int *on)
{
    int brief = 0, turned = 0;
    for (int i = 0; i < count; i++) {
        const int now = fg_short_of(ms[i] * 1e-3, fg_least_of(n, 1.0 / hz, 0.0), fg_back(n), brief);
        turned += now != brief;
        brief = now;
    }
    *on = !brief;
    return turned;
}

// Frames of `ms` by turns, `count` of them, through the bridge's own clock at 60 Hz: how often the generator is turned on
// or off after the first 60, and whether it is on at the end.
static int waver(double n, const double *ms, int of, int count, int *on)
{
    int brief = 0, turned = 0;
    fg_last = 0; fg_fps = -1.0; fg_dt = 0.1; fg_dt_was[0] = fg_dt_was[1] = 0.0;
    for (int i = 0; i < count; i++) {
        clock_is += (u64)(ms[i % of] * 1e6);
        fg_tick();
        const int now = fg_short_of(fg_dt, fg_least_of(n, 1.0 / 60.0, 0.0), fg_back(n), brief);
        turned += i >= 60 && now != brief;
        brief = now;
    }
    *on = !brief;
    return turned;
}

int main(void)
{
    // A mode's rate, a mode without one, and nothing known.
    near("120 Hz", fg_refresh_of(120.0, 60.0), 1.0 / 120.0);
    near("59.94 Hz", fg_refresh_of(59.94, 60.0), 1.0 / 59.94);
    near("no rate, the screen says 120", fg_refresh_of(0.0, 120.0), 1.0 / 120.0);
    near("nothing known", fg_refresh_of(0.0, 0.0), 1.0 / 60.0);
    near("no display of this number", fg_display_refresh(0xfffffff0u, 0.0), 1.0 / 60.0);
    // The main display's until the main thread has looked; then what it saw, each time.
    const double main_one = fg_display_refresh(CGMainDisplayID(), 0.0);
    near("before the first look", fg_refresh(), main_one);
    is("the same again is no change", fg_refresh_set(main_one), 0);
    is("another display", fg_refresh_set(1.0 / 144.0), 1);
    near("the other display's", fg_refresh(), 1.0 / 144.0);
    is("back", fg_refresh_set(main_one), 1);
    near("the main one's again", fg_refresh(), main_one);

    // The tester's case: a main display of 60 Hz, the window on one of 120, frames of 41 ms. The place meant is 20.5 ms.
    near("a hold by the wrong refresh", fg_hold_steps(0.041, 1.0 / 60.0, 1.0) * (1.0 / 60.0), 1.0 / 60.0);
    near("by the right one", fg_hold_steps(0.041, 1.0 / 120.0, 1.0) * (1.0 / 120.0), 2.0 / 120.0);
    near("asked of 120 Hz by the wrong refresh", fg_hold(0.041, 1.0 / 60.0, 1.0), 0.5 / 60.0);
    near("asked of it by the right one", fg_hold(0.041, 1.0 / 120.0, 1.0), 1.5 / 120.0);
    // VICTORY_FRAMEGEN_GRID there: counted by 60 Hz every whole refresh of the display is a "half" one.
    double wrong = 0.0, right = 0.0;
    for (int i = 0; i < 200; i++) {
        wrong = fg_grid_next(wrong, 1.0 / 60.0, 0.5 / 60.0, 1.0 / 120.0);
        right = fg_grid_next(right, 1.0 / 120.0, 1.5 / 120.0, 2.0 / 120.0);
    }
    is("half refreshes by the wrong refresh", fg_grid_fine(wrong, 0), 1);
    is("none by the right one", fg_grid_fine(right, 0), 0);

    // The limit: 1.9 unless said otherwise.
    near("unset", fg_least_n(NULL), 1.9);
    near("2.4", fg_least_n("2.4"), 2.4);
    near("1", fg_least_n("1"), 1.9);
    near("1.94", fg_least_n("1.94"), 1.94);
    near("1.98, too near to 2", fg_least_n("1.98"), 1.9);
    for (double n = 1.5; n <= 1.941; n += 0.01) is("a limit under 2.0: thirty a second at 60 Hz has it back", fg_short_of(1.0 / 30.0, fg_least_of(n, 1.0 / 60.0, 0.0), fg_back(n), 1), 0);
    near("words", fg_least_n("few"), 1.9);
    near("the limit asked for with nothing set", fg_least(1.0 / 60.0, 0.0), 1.9 / 60.0);
    near("60 Hz as before", fg_least_of(2.4, 1.0 / 60.0, 0.0), 0.04);
    near("120 Hz as before", fg_least_of(2.4, 1.0 / 120.0, 0.0), 0.02);
    near("VICTORY_FRAMEGEN_MAX=60 at 120 Hz", fg_least_of(2.4, 1.0 / 120.0, 60.0), 0.04);
    near("1.9 at 60 Hz", fg_least_of(1.9, 1.0 / 60.0, 0.0), 1.9 / 60.0);
    near("1.9 at 120 Hz", fg_least_of(1.9, 1.0 / 120.0, 0.0), 1.9 / 120.0);
    near("back a tenth later, as before", fg_back(2.4), 1.1);
    int on;
    const double thirty[] = { 36, 33.3, 33.6, 33.0, 33.3, 34, 32.8, 33.3 }, dip[] = { 33.3, 31, 32.5, 31.9, 33.3, 33.4, 33.2 }, fast[] = { 30, 31, 32, 30, 32.5, 31 };
    is("30 a second at 60 Hz with 2.4: turned off at once", turns(2.4, 60, thirty, 8, &on), 1);
    is("and stays so", on, 0);
    is("with 1.9: never turned off", turns(1.9, 60, thirty, 8, &on), 0);
    is("a short dip: off and on again, once", turns(1.9, 60, dip, 7, &on), 2);
    is("on at the end", on, 1);
    turns(1.9, 60, fast, 6, &on);
    is("over 31 a second: off, and not to and fro", on, 0);
    is("at 120 Hz neither turns off at 30 a second", turns(2.4, 120, thirty, 8, &on) + turns(1.9, 120, thirty, 8, &on), 0);
    // Thirty a second whose frames take 31 to 35 ms, by the smoothed time the bridge goes by: it stays on, by turns, in
    // runs of short and long ones, and at random; and comes back once after a second of 28 ms.
    const double turn[] = { 31, 35.6667 }, runs[] = { 31, 31, 31, 31, 31, 31, 35, 35, 35, 35, 35, 35, 35, 35 };
    is("31 and 35.7 by turns", waver(1.9, turn, 2, 3000, &on), 0);
    is("on", on, 1);
    is("runs of 31 and 35", waver(1.9, runs, 14, 3000, &on), 0);
    is("on", on, 1);
    static double any[6000];
    srand(1);
    for (int i = 0; i < 6000; i++) any[i] = 31.0 + 4.6667 * rand() / RAND_MAX;
    is("31 to 35.7 at random", waver(1.9, any, 6000, 6000, &on), 0);
    is("on", on, 1);
    for (int i = 0; i < 6000; i++) if (i >= 1000 && i < 1036) any[i] = 28.0;
    is("a second of 28 ms among them: off, and on again", waver(1.9, any, 6000, 6000, &on), 2);
    is("on", on, 1);
    if (!failed) puts("framegen screen: passed");
    return failed;
}
C
/usr/bin/clang -std=gnu11 -Wall -O1 -I"$tmp" -o "$tmp/test" "$tmp/test.c" -framework CoreGraphics
"$tmp/test"
