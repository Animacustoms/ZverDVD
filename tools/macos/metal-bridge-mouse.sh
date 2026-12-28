#!/bin/sh
# Part of the Metal bridge's Objective-C source (tools/macos/metal-bridge.sh),
# printed in its place there: the mouse as AppKit has it (VICTORY_MOUSE=direct;
# crates/victory-hle/src/mouse/). Kept apart so that each script stays small.
#
# From Florida v0.10.2 (scripts/build/metal-bridge-mouse.sh and `poll_mouse` of
# metal-bridge.sh, GPL-3.0-or-later), without its mods, web windows, on-screen
# hints, window style, dialogs and shortcuts of its own.
cat <<'OBJC'
// mac: the mouse as AppKit has it (VICTORY_MOUSE=direct; from Florida v0.10.2, GPL-3.0-or-later). A click in the
// picture takes the mouse: the pointer hides and stays where it is, and the events' deltas are the motion, with no edge
// of the screen in the way. Command, Option+Esc, F8, the window losing the keyboard and a gamepad in use let it go.
// While the title shows a menu or the map the pointer is free and its place in the picture is told instead.
// Nothing here runs without a first `poll_mouse`, which only that mode makes. All state but the counts under
// `mouse_lock` and the atomics belongs to the main thread.
struct poll_mouse_args {
    double dx, dy, scroll_y, cursor_x, cursor_y; // out: motion in points, the wheel, the pointer in the picture (0..1)
    u64 screen;  // in: 1 a menu or the map is up, 2 a gamepad is in use, 4 the title takes no mouse now
    u64 buttons; // out: 1 left, 2 right, 4 middle, 8 and 16 the side ones; a press between two polls is not lost
    u64 captured, command, scroll_precise, cursor_valid, ok; // out
};
enum { MOUSE_MENU = 1, MOUSE_PAD = 2, MOUSE_BLOCKED = 4 };
static os_unfair_lock mouse_lock = OS_UNFAIR_LOCK_INIT;
static double mouse_dx, mouse_dy, mouse_scroll, mouse_x, mouse_y;
static uint32_t mouse_held, mouse_pressed;
static int mouse_precise, mouse_xy_valid;
static _Atomic u64 mouse_screen;
static _Atomic int mouse_captured, mouse_command, mouse_ready, mouse_asked;
static int mouse_back_after_menu;
static u64 mouse_key_ns;
static __weak NSWindow *mouse_window;

static int mouse_is(u64 what) { return (atomic_load(&mouse_screen) & what) != 0; }
static int mouse_in_front(void)
{
    NSWindow *w = mouse_window;
    return w && w.isKeyWindow && NSApp.isActive;
}
static void mouse_take(int on)
{
    if (on == atomic_load(&mouse_captured)) return;
    if (on) {
        CGAssociateMouseAndMouseCursorPosition(false);
        [NSCursor hide];
    } else {
        CGAssociateMouseAndMouseCursorPosition(true);
        [NSCursor unhide];
    }
    os_unfair_lock_lock(&mouse_lock);
    // (What was moved or held before belongs to neither side.)
    mouse_dx = mouse_dy = mouse_scroll = 0.0;
    mouse_held = mouse_pressed = 0;
    mouse_xy_valid = 0;
    atomic_store(&mouse_captured, on);
    os_unfair_lock_unlock(&mouse_lock);
}
// Let go for good: a menu that closes does not take it again.
static void mouse_let_go(void)
{
    mouse_back_after_menu = 0;
    mouse_take(0);
}
static void mouse_lost(void)
{
    atomic_store(&mouse_command, 0);
    mouse_let_go();
    os_unfair_lock_lock(&mouse_lock);
    mouse_held = mouse_pressed = 0;
    mouse_xy_valid = 0;
    os_unfair_lock_unlock(&mouse_lock);
}
static void mouse_button(uint32_t bit, int down)
{
    os_unfair_lock_lock(&mouse_lock);
    if (down) { mouse_held |= bit; mouse_pressed |= bit; } else mouse_held &= ~bit;
    os_unfair_lock_unlock(&mouse_lock);
}
static void mouse_wheel(double by, int precise)
{
    if (!isfinite(by) || by == 0.0) return;
    os_unfair_lock_lock(&mouse_lock);
    mouse_scroll += by;
    mouse_precise = precise;
    os_unfair_lock_unlock(&mouse_lock);
}
static uint32_t mouse_other_bit(NSInteger number) { return number == 3 ? 8u : number == 4 ? 16u : 4u; }

// The pointer's place in the picture: `picture_on` is where the present put it in the window.
static void mouse_place(NSEvent *event)
{
    NSView *view = mouse_window.contentView;
    if (!view || event.window != mouse_window) return;
    const NSRect b = view.bounds;
    if (b.size.width <= 1.0 || b.size.height <= 1.0) return;
    const NSPoint at = [view convertPoint:event.locationInWindow fromView:nil];
    const double wx = at.x / b.size.width, wy = view.isFlipped ? at.y / b.size.height : 1.0 - at.y / b.size.height;
    const double w = atomic_load(&picture_on[2]), h = atomic_load(&picture_on[3]);
    const double x = w > 0.0 ? (wx - atomic_load(&picture_on[0])) / w : wx;
    const double y = h > 0.0 ? (wy - atomic_load(&picture_on[1])) / h : wy;
    const int in = x >= 0.0 && x <= 1.0 && y >= 0.0 && y <= 1.0;
    os_unfair_lock_lock(&mouse_lock);
    if (in) { mouse_x = x; mouse_y = y; }
    mouse_xy_valid = in;
    os_unfair_lock_unlock(&mouse_lock);
}

// A left press with the mouse free: in a menu it is a click, in the world it takes the mouse. Not on the title bar, not
// with the click that brought the window to the front, not with Command and not while the title takes no mouse.
static void mouse_left_free(NSEvent *event)
{
    NSView *view = mouse_window.contentView;
    if (!view || event.window != mouse_window || !mouse_in_front()) return;
    const NSPoint at = [view convertPoint:event.locationInWindow fromView:nil];
    if (!NSPointInRect(at, view.bounds)) return;
    if (mouse_is(MOUSE_MENU)) {
        mouse_place(event);
        mouse_back_after_menu = 1;
        mouse_button(1u, 1);
        return;
    }
    const NSWindowStyleMask style = mouse_window.styleMask;
    const double from_top = view.isFlipped ? at.y : view.bounds.size.height - at.y;
    const int bar = (style & NSWindowStyleMaskFullSizeContentView) && (style & NSWindowStyleMaskTitled)
        && !(style & NSWindowStyleMaskFullScreen) && from_top < 32.0;
    const int fresh = mouse_key_ns && now_ns() - mouse_key_ns < 150000000ull;
    if (!bar && !fresh && !mouse_is(MOUSE_BLOCKED) && !(event.modifierFlags & NSEventModifierFlagCommand)) mouse_take(1);
}

static void mouse_event(NSEvent *event)
{
    if (!mouse_window) mouse_window = ((__bridge NSView *)metal_view).window;
    const NSEventType type = event.type;
    if (type == NSEventTypeFlagsChanged || type == NSEventTypeKeyDown) {
        if (!mouse_in_front()) return;
        const NSEventModifierFlags mods = event.modifierFlags;
        const int command = (mods & NSEventModifierFlagCommand) != 0;
        atomic_store(&mouse_command, command);
        // The system's own shortcuts (Command and a key) go on to it with the pointer free.
        if (command) { mouse_let_go(); return; }
        if (type != NSEventTypeKeyDown || event.isARepeat) return;
        if (event.keyCode == 53 && (mods & NSEventModifierFlagOption)) mouse_let_go(); // Option+Esc
        if (event.keyCode == 100) { // F8
            if (atomic_load(&mouse_captured)) mouse_let_go();
            else if (!mouse_is(MOUSE_MENU | MOUSE_BLOCKED)) mouse_take(1);
        }
        return;
    }
    // A release always counts, wherever it is.
    if (type == NSEventTypeLeftMouseUp) { mouse_button(1u, 0); return; }
    if (type == NSEventTypeRightMouseUp) { mouse_button(2u, 0); return; }
    if (type == NSEventTypeOtherMouseUp) { mouse_button(mouse_other_bit(event.buttonNumber), 0); return; }
    if (atomic_load(&mouse_captured)) {
        if (!mouse_in_front()) { mouse_lost(); return; }
        if (type == NSEventTypeLeftMouseDown) mouse_button(1u, 1);
        else if (type == NSEventTypeRightMouseDown) mouse_button(2u, 1);
        else if (type == NSEventTypeOtherMouseDown) mouse_button(mouse_other_bit(event.buttonNumber), 1);
        else if (type == NSEventTypeScrollWheel) {
            if (event.momentumPhase == NSEventPhaseNone) mouse_wheel(event.scrollingDeltaY, event.hasPreciseScrollingDeltas);
        } else if (type != NSEventTypeMagnify) {
            const double dx = event.deltaX, dy = event.deltaY;
            if (!isfinite(dx) || !isfinite(dy)) return;
            os_unfair_lock_lock(&mouse_lock);
            mouse_dx += dx;
            mouse_dy += dy;
            os_unfair_lock_unlock(&mouse_lock);
        }
        return;
    }
    if (type == NSEventTypeLeftMouseDown) { mouse_left_free(event); return; }
    if (!mouse_is(MOUSE_MENU) || event.window != mouse_window || !mouse_in_front()) return;
    if (type == NSEventTypeScrollWheel) {
        if (event.momentumPhase == NSEventPhaseNone) mouse_wheel(event.scrollingDeltaY, event.hasPreciseScrollingDeltas);
    } else if (type == NSEventTypeMagnify) {
        mouse_wheel(event.magnification * 40.0, 1); // two fingers apart: the map's zoom
    } else {
        mouse_place(event);
        if (type == NSEventTypeRightMouseDown) mouse_button(2u, 1);
        else if (type == NSEventTypeOtherMouseDown) mouse_button(mouse_other_bit(event.buttonNumber), 1);
    }
}

// On the main thread, once.
static void mouse_install(void)
{
    if (atomic_load(&mouse_ready)) return;
    mouse_window = ((__bridge NSView *)metal_view).window;
    NSNotificationCenter *nc = NSNotificationCenter.defaultCenter;
    void (^lost)(NSNotification *) = ^(__unused NSNotification *note) { mouse_lost(); };
    void (^window_lost)(NSNotification *) = ^(NSNotification *note) { if (note.object == mouse_window) mouse_lost(); };
    [nc addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil usingBlock:lost];
    [nc addObserverForName:NSApplicationWillHideNotification object:nil queue:nil usingBlock:lost];
    [nc addObserverForName:NSApplicationWillTerminateNotification object:nil queue:nil usingBlock:lost];
    [nc addObserverForName:NSWindowDidResignKeyNotification object:nil queue:nil usingBlock:window_lost];
    [nc addObserverForName:NSWindowDidMiniaturizeNotification object:nil queue:nil usingBlock:window_lost];
    [nc addObserverForName:NSWindowWillCloseNotification object:nil queue:nil usingBlock:window_lost];
    [nc addObserverForName:NSWindowDidBecomeKeyNotification object:nil queue:nil usingBlock:^(NSNotification *note) {
        if (note.object == mouse_window) mouse_key_ns = now_ns();
    }];
    const NSEventMask mask = NSEventMaskMouseMoved | NSEventMaskLeftMouseDragged | NSEventMaskRightMouseDragged
        | NSEventMaskOtherMouseDragged | NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp | NSEventMaskRightMouseDown
        | NSEventMaskRightMouseUp | NSEventMaskOtherMouseDown | NSEventMaskOtherMouseUp | NSEventMaskScrollWheel
        | NSEventMaskMagnify | NSEventMaskKeyDown | NSEventMaskFlagsChanged;
    // Every event goes on to the window as it came.
    [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *event) { mouse_event(event); return event; }];
    atomic_store(&mouse_ready, 1);
    fprintf(stderr, "victory_metal: VICTORY_MOUSE: the mouse is read from AppKit; a click in the picture takes it, Command, Option+Esc or F8 lets it go\n");
}

// The title's screen changed or a gamepad came into use: the pointer is let go or taken again.
static void mouse_follow(u64 before, u64 now)
{
    if ((now & MOUSE_PAD) && !(before & MOUSE_PAD)) mouse_let_go();
    if ((now & MOUSE_MENU) && !(before & MOUSE_MENU)) {
        if (atomic_load(&mouse_captured)) { mouse_take(0); mouse_back_after_menu = 1; }
    } else if (!(now & MOUSE_MENU) && (before & MOUSE_MENU)) {
        os_unfair_lock_lock(&mouse_lock);
        mouse_xy_valid = 0;
        os_unfair_lock_unlock(&mouse_lock);
        const int again = mouse_back_after_menu;
        mouse_back_after_menu = 0;
        // (By what the screen is now: another menu may be up since.)
        if (again && !mouse_is(MOUSE_MENU | MOUSE_PAD | MOUSE_BLOCKED) && !atomic_load(&mouse_command) && mouse_in_front())
            mouse_take(1);
    }
}

// 44 (VICTORY_MOUSE=direct; ABI 56): what the mouse did since the last call.
static NTSTATUS poll_mouse(void *p)
{
    struct poll_mouse_args *a = p;
    const u64 screen = a->screen;
    memset(a, 0, sizeof *a);
    a->screen = screen;
    if (!atomic_load(&mouse_ready)) {
        atomic_store(&mouse_screen, screen);
        if (metal_view && !atomic_exchange(&mouse_asked, 1)) on_queue(dispatch_get_main_queue(), ^{ mouse_install(); });
        return 0;
    }
    const u64 before = atomic_exchange(&mouse_screen, screen);
    if (before != screen) on_queue(dispatch_get_main_queue(), ^{ mouse_follow(before, screen); });
    os_unfair_lock_lock(&mouse_lock);
    a->dx = mouse_dx;
    a->dy = mouse_dy;
    a->scroll_y = mouse_scroll;
    a->cursor_x = mouse_x;
    a->cursor_y = mouse_y;
    a->cursor_valid = (u64)mouse_xy_valid;
    a->buttons = mouse_held | mouse_pressed;
    a->scroll_precise = (u64)mouse_precise;
    a->captured = (u64)atomic_load(&mouse_captured);
    mouse_dx = mouse_dy = mouse_scroll = 0.0;
    mouse_pressed = 0;
    os_unfair_lock_unlock(&mouse_lock);
    a->command = (u64)atomic_load(&mouse_command);
    a->ok = 1;
    return 0;
}

OBJC
