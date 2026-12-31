#!/bin/sh
# Part of the Metal bridge's Objective-C source (tools/macos/metal-bridge.sh),
# printed in its place there, before `submit`: the title's command buffers on
# Metal 4 (VICTORY_METAL4_CMD=1, off by default). Metal 3 stays as it is.
#
# After WinMac by sahib453 and the WinMac contributors
# (https://github.com/sahib453/WinMac, 0fe7aa29, tools/metal/bridge/
# mtl4-cmd-state.h, mtl4-cmd-submit.h, GPL-3.0-or-later, credit required:
# NOTICE.txt), changed: the start with its way back to Metal 3, the ring of
# command buffers, the halt after a fault and its classes, the limit of a wait,
# the hand-over between the two queues, the argument tables, the slot turned
# over before an indirect mesh draw. That every stage waits for every stage is
# HybridMac's setting for M1 to M4 (docs there; GPL-3.0-or-later). Ours: the
# encoders below that answer Metal 3's calls, so that `submit` is one for both.
cat <<'OBJC'
// VICTORY_METAL4_CMD=1 (off by default): the title's command buffers go to a Metal 4 queue. `submit` encodes as it does:
// what it takes for a Metal 3 command buffer and its encoders are the objects below, which answer the same calls and pass
// them on. A dispatch encoder and a copy encoder in a row are one Metal 4 encoder with a barrier between them. What Metal 3
// binds, argument tables hold; bytes go into a buffer of the ring's slot. Metal orders nothing by itself here and keeps
// nothing resident: every resource is in the residency set (`own_resident` for our own), and the order is by fences,
// barriers and, against the Metal 3 queue (what falls back to it), a shared event.
//   VICTORY_METAL4_OVERLAP=1 (off): fences wait and are updated by the stages `submit` names (VICTORY_METAL_RR_FRAG_WAIT and
//     the others work). Without it every encoder waits with all its stages for all stages of the one before.
//   VICTORY_METAL4_FIT=1 (off; with OVERLAP): of the waits that Metal 4 has here and Metal 3 has not, those are left out for which the
//     order is Metal 3's without them (`m4_fit`).
//   VICTORY_METAL4_EARLY=1 (off): a command buffer of the title's that takes long to encode is sent in parts, so that the GPU does not
//     stand while the rest of it is encoded: at the start of a render pass, once VICTORY_METAL4_EARLY_US (400) went by since the part
//     was begun (`m4_early_due`). After WinMac's EARLY_COMMIT (M4_FLUSH_MID_CB in mtl4-cmd-submit.h; its threshold is 2 ms).
//   VICTORY_METAL4_HALT_ON_FAULT=0 (on by default): stay on Metal 4 after a lost queue or three timeouts within 15 s.
//   VICTORY_METAL4_WAIT_SECS (20; 6 to 60): how long the GPU may finish nothing of what Metal 4 was given. After half of it
//     Metal 4 is left; at its end the game is stopped with a line, "Metal 4: STOPPED".
//   VICTORY_METAL4_FX=0 (on by default): MetalFX's upscaler goes to the Metal 3 queue in the middle of the command buffer, with two
//     hand-overs, as it does where Metal 4's (MTL4FXTemporalScaler) is not to be had. On, it is encoded into the command buffer itself.
//   VICTORY_METAL4_PRESENT=0 (on by default): presents go to the Metal 3 queue. On, each is a command buffer on a Metal 4 queue of
//     their own, as WinMac's present_mtl4 has it (tools/metal/bridge/mtl4-fx.h): that queue waits for the title's work before it and
//     for the drawable, draws and signals it, and it is presented. The title's queue never waits for a drawable (`m4_after_shows`). The passes, the pipelines and the layer are the same as on Metal 3.
//   VICTORY_METAL4_FG=0 (on by default): the frame generator's copies and the frames it makes, MetalFX's interpolator too, go to the
//     Metal 3 queue. On, they are command buffers on Metal 4's. Its pictures are presents (VICTORY_METAL4_PRESENT).
//   VICTORY_METAL4_CHECK=1 (off; slow): each resource an encoder is given is looked up in the residency set; one that is
//     not there is said.
// The end is that all of a frame is Metal 4's. Whatever still goes to the Metal 3 queue is a FALLBACK in the log, with its reason
// and the frame, to be looked for and mended; "Metal 4: TOTAL" at the end of the process says how many frames were whole (`m4_fell`).
// Whatever is not known here (a call, a table's place) is said, and the command buffer, of which nothing was sent yet, is
// encoded again on Metal 3, where the rest of the run stays. So it is after a fault, too.
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 260000
enum { M4_RING_ALL = 128, M4_PARTS = 8, M4_FENCES = 5, M4_BYTES = 256 * 1024, M4_SEEN = 64, M4_FAULTS = 16 };
enum { M4_BUFS_C = 8, M4_TEXS_C = 10, M4_BUFS_R = 31, M4_TEXS_R = 4, M4_WAR_SLOT = 30 }; // (M4_TEXS_R: the presents' fragment textures)
enum { M4_VERTEX, M4_FRAGMENT, M4_MESH, M4_OBJECT }; // the draws' argument tables
#define M4_CE_STAGES (MTLStageDispatch | MTLStageBlit | MTLStageAccelerationStructure)
#define M4_RENDER_STAGES (MTLRenderStageVertex | MTLRenderStageFragment | MTLRenderStageObject | MTLRenderStageMesh)
#define M4_WORK_STAGES (MTLStageDispatch | MTLStageBlit | MTLStageFragment | MTLStageTile) // what `fence` is updated after
#define M4_FLUSH_ALL (MTL4VisibilityOptionDevice | MTL4VisibilityOptionResourceAlias)

static _Atomic int m4_on;    // command buffers go to Metal 4 (set once by m4_init; cleared for good by m4_leave)
static _Atomic int m4_fault; // its queue is lost (access revoked): it runs and signals nothing more
static int m4_drained;       // it was left, and all it was given has ended: nothing waits for it any more (under submit_lock)
static _Atomic int m4_mended; // a fault it was not left for: the next encoder waits for the whole queue
static _Atomic u64 m4_serial; // the last serial given to Metal 4
static __strong id m4_q;     // id<MTL4CommandQueue>
// The presents' queue (id<MTL4CommandQueue>). Present `n` begins once the title's queue has come to `m4_show_to` n, and signals
// `m4_show_over` n when it was drawn. `m4_show_waited`: the last the title's queue was told to wait for.
static __strong id m4_show_q;
static id<MTLSharedEvent> m4_show_to, m4_show_over;
static _Atomic u64 m4_show_n, m4_show_waited;
enum { M4_SHOWS = 8 };
static struct m4_shown { _Atomic(const void *) t[M4_SHOWS]; int n, full; } m4_show_is, m4_show_was; // what the present being encoded reads, and the one before it
static int m4_apart;             // the open command buffer is a present's, for that queue: no fence of the title's queue is in it
static int m4_show_all;          // the next command buffer waits for the last present, not for the one before it
static _Atomic int m4_show_lost; // their queue is lost: nothing waits for a present
static _Atomic int m4_show_hold; // so too: something the last present reads was let go
static dispatch_queue_t m4_fed; // where the ends of command buffers are taken, one after another
static NSMutableArray *m4_fifo; // the submissions in flight in their order (on m4_fed alone)
// The order against the Metal 3 queue, under submit_lock: the event, the last value given out; whether Metal 4 has work the
// Metal 3 queue has not been told to wait for; the value it waits for; the value Metal 4 is to wait for next (0: none).
static id<MTLSharedEvent> m4_xev;
static _Atomic u64 m4_xval;
static int m4_dirty;
static u64 m4_handed, m4_due;
static id<MTLFence> m4_fence[M4_FENCES]; // in place of fence, gfence, cfence, pfence[0], pfence[1]; without OVERLAP the first alone
static struct m4_slot {
    __strong id alloc, cb; // id<MTL4CommandAllocator>, id<MTL4CommandBuffer>
    u64 held;              // what `alloc` held before its last use (bytes; VICTORY_METAL_FRAME_COSTS=1)
    __strong dispatch_semaphore_t free;
    __strong id<MTLBuffer> bytes;
    u64 used;
    int shows; // a present had it last
} m4_ring[M4_RING_ALL];
static int M4_RING = 64;         // of them in use; all with VICTORY_METAL4_EARLY (set by `m4_make`)
static u64 m4_next;
static __strong id m4_at_c, m4_at_r[4]; // id<MTL4ArgumentTable>
static __strong id<MTLBuffer> m4_war;
static uint32_t m4_war_turn;
static _Atomic u64 m4_ring_ns, m4_ring_n, m4_n_buffers, m4_n_compute, m4_n_joined, m4_n_render, m4_n_barriers, m4_n_copy_barriers, m4_n_fx;
static _Atomic u64 m4_n_pass; // barriers within passes
static _Atomic u64 m4_n_within; // fences waited for in the middle of an encoder
static _Atomic u64 m4_n_far; // copies that met one before them by the title's memory alone, under another buffer
static _Atomic u64 m4_n_alias_pass; // of `m4_n_alias`, those at the head of a pass
static _Atomic u64 m4_n_whole, m4_n_alias, m4_n_flushed; // waits for the whole queue; barriers for the memory textures share; those within an encoder that say so too

static int m4_flag(const char *name, int otherwise)
{
    const char *v = getenv(name);
    return v && *v ? strcmp(v, "0") != 0 : otherwise;
}
static int m4_overlap(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL4_OVERLAP", 0);
    return on;
}
// VICTORY_METAL4_FIT=1. What it changes, each time to what orders the same work on Metal 3:
// - MetalFX and the interpolator: the encoder before them waits for kernels, copies and pixels, not for every stage; behind them no
//   encoder waits for the whole queue, but the next that waits for `fence`, which they update, has its barrier for the same stages;
// - an encoder that goes on in the open one waits for what is in it only if that updates a fence it waits for;
// - a barrier the title asks for between two dispatches of an encoder writes back what Metal 3's does, not shared memory too.
// Left as they are: the short encoder before MetalFX (it reads targets that share memory, and a fence says nothing of caches); the
// barriers for shared memory (`m4_owe`), which hold back nothing a fence does not; shared memory at a joint of two encoders.
static int m4_fit(void)
{
    static int on = -1;
    if (on < 0) on = m4_overlap() && m4_flag("VICTORY_METAL4_FIT", 0);
    return on;
}
// VICTORY_METAL4_LEAN=1 (off): a buffer's address and length are asked of Metal once a command buffer, not at each call that names it.
// And a pass of the title's is described once, in Metal 4's own kind, not in Metal 3's and then again, and in one description kept for all.
// And `submit` calls what encodes draws, kernels and their offsets here by itself, not through the encoder's object (`M4_OR`).
static int m4_lean(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL4_LEAN", 0);
    return on;
}
// VICTORY_METAL4_EARLY=1 (off), VICTORY_METAL4_EARLY_US (400): how long (ns) a part of a command buffer of the title's is encoded before
// it is sent at the next pass; 0: they go whole. With VICTORY_METAL4_EARLY_US=0 (1 here) it is cut at every pass, whatever the GPU
// has to do: for tests.
static u64 m4_early_ns(void)
{
    static u64 ns;
    static int asked;
    if (!asked) {
        const char *v = getenv("VICTORY_METAL4_EARLY_US");
        const long us = v && *v ? atol(v) : 400;
        if (m4_flag("VICTORY_METAL4_EARLY", 0)) ns = us <= 0 ? 1 : (u64)us * 1000;
        asked = 1;
    }
    return ns;
}
enum { M4_EARLY_MOST = 3 };       // cuts in one command buffer of the title's
static _Atomic int m4_flying;     // what the title's queue was given and has not told the end of
static _Atomic u64 m4_n_early, m4_n_early_of, m4_n_early_busy, m4_n_early_full, m4_n_early_lost; // cuts; command buffers cut; passes
                                  // late enough where the GPU had work, or no slot was free; tails dropped (`m4_cut_off`)
static int m4_halts(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL4_HALT_ON_FAULT", 1);
    return on;
}
static int m4_wait_secs(void)
{
    static int s = 0;
    if (!s) {
        const char *v = getenv("VICTORY_METAL4_WAIT_SECS");
        const int n = v && *v ? atoi(v) : 20;
        s = n < 6 ? 6 : n > 60 ? 60 : n;
    }
    return s;
}
static int m4_checks(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL4_CHECK", 0);
    return on;
}

// What went to the Metal 3 queue though Metal 4 was asked for, by kind: how often, and the first reason. The first four of a kind are
// said, and each whose reason differs from the last one's, up to 24. `m4_mixed`: the frame being made has had one.
static struct { u64 n, said; const char *name; char first[360], last[360]; } m4_fells[M4_FELLS] = {
    { .name = "Metal 4 was left" }, { .name = "MetalFX by the Metal 3 queue" }, { .name = "a present by the Metal 3 queue" },
    { .name = "the frame generator by the Metal 3 queue" }, { .name = "another command buffer of the Metal 3 queue" } };
static os_unfair_lock m4_fells_lock = OS_UNFAIR_LOCK_INIT;
static _Atomic int m4_mixed;
static _Atomic u64 m4_frames, m4_frames_whole;
static void m4_fell(int kind, const char *why)
{
    int say;
    atomic_store(&m4_mixed, 1);
    os_unfair_lock_lock(&m4_fells_lock);
    const u64 n = ++m4_fells[kind].n;
    say = n <= 4 || (m4_fells[kind].said < 24 && strncmp(m4_fells[kind].last, why, sizeof m4_fells[kind].last - 1));
    if (say) {
        m4_fells[kind].said++;
        snprintf(m4_fells[kind].last, sizeof m4_fells[kind].last, "%s", why);
        if (n == 1) snprintf(m4_fells[kind].first, sizeof m4_fells[kind].first, "%s", why);
    }
    os_unfair_lock_unlock(&m4_fells_lock);
    if (say) fprintf(stderr, "victory_metal: Metal 4: FALLBACK at %.1f s, frame %llu: %s (%llu so far): %s\n", tl_now(), atomic_load(&present_no), m4_fells[kind].name, n, why);
}
static void wk_frame(void);
static void wk_say(void);
static void m4_frame(void)
{
    if (!m4_q) return;
    wk_frame();
    const int mixed = atomic_exchange(&m4_mixed, 0);
    atomic_fetch_add(&m4_frames, 1);
    if (!mixed && atomic_load(&m4_on)) atomic_fetch_add(&m4_frames_whole, 1);
}
static void m4_total(void)
{
    if (!m4_q) return;
    wk_say();
    char line[2600];
    const u64 all = atomic_load(&m4_frames), whole = atomic_load(&m4_frames_whole);
    u64 fells = 0;
    int at = 0;
    os_unfair_lock_lock(&m4_fells_lock);
    for (int i = 0; i < M4_FELLS; i++) {
        fells += m4_fells[i].n;
        if (m4_fells[i].n && at < (int)sizeof line)
            at += snprintf(line + at, sizeof line - (size_t)at, "; %s: %llu (the first: %s)", m4_fells[i].name, m4_fells[i].n, m4_fells[i].first);
    }
    os_unfair_lock_unlock(&m4_fells_lock);
    fprintf(stderr, "victory_metal: Metal 4: TOTAL: %llu of %llu frames whole on Metal 4 (%.2f %%; whole: nothing of the title's work, MetalFX, a present or the frame generator "
            "went to the Metal 3 queue between two presents; what the start sends there is not counted), %llu fallbacks%s\n", whole, all,
            all ? 100.0 * (double)whole / (double)all : 0.0, fells, fells ? line : ", none of any kind");
}

// Our own buffers and textures, which Metal 3 makes resident where they are bound: in the set from their making on, taken out
// when `retire` lets them go. Once Metal 4 was started, to the end of the run (left or not).
static _Atomic int m4_owns;
static void own_resident(id<MTLAllocation> a)
{
    if (a && atomic_load_explicit(&m4_owns, memory_order_relaxed)) make_resident(a);
}
static void own_left(id a)
{
    if (!a || !atomic_load_explicit(&m4_owns, memory_order_relaxed) || ![a conformsToProtocol:@protocol(MTLResource)]) return;
    os_unfair_lock_lock(&residency_lock);
    [residency removeAllocation:(id<MTLAllocation>)a];
    residency_dirty = 1;
    os_unfair_lock_unlock(&residency_lock);
}
// One of ours put in another's place: Metal 3's command buffers keep what they name, Metal 4's do not.
static void own_replaced(id a)
{
    if (a && atomic_load_explicit(&m4_owns, memory_order_relaxed)) retire(a);
}
static void own_once(id<MTLAllocation> a)
{
    if (!a || !atomic_load_explicit(&m4_owns, memory_order_relaxed)) return;
    make_resident(a);
    retire(a);
}
// (Asked at every draw and binding: without VICTORY_METAL4_CHECK it is to cost one look at a number, with no call and nothing retained.)
#define m4_check(r_) do { if (__builtin_expect(m4_checks(), 0)) m4_check_now(r_); } while (0)
static void m4_check_now(id<MTLResource> r)
{
    if (!r) return;
    id<MTLResource> base = r;
    if ([r conformsToProtocol:@protocol(MTLTexture)]) {
        id<MTLTexture> t = (id<MTLTexture>)r;
        while (t.parentTexture) t = t.parentTexture;
        if (t.framebufferOnly || t.iosurface) return; // (a drawable's: in the layer's own set)
        base = t.buffer ? (id<MTLResource>)t.buffer : (id<MTLResource>)t;
    }
    id<MTLHeap> heap = base.heap;
    os_unfair_lock_lock(&residency_lock);
    const BOOL there = [residency containsAllocation:heap ? (id<MTLAllocation>)heap : (id<MTLAllocation>)base];
    os_unfair_lock_unlock(&residency_lock);
    static _Atomic u64 missing;
    if (!there && atomic_fetch_add(&missing, 1) < 40)
        fprintf(stderr, "victory_metal: Metal 4: VICTORY_METAL4_CHECK: NOT IN THE RESIDENCY SET: a %s of %lu bytes (%s)\n",
                [r conformsToProtocol:@protocol(MTLTexture)] ? "texture" : "buffer", (unsigned long)base.allocatedSize, r.label.UTF8String ?: "no label");
}

// Everything that waits for Metal 4's queue is let go: only once the queue is lost, and will run nothing more. (Up to its own
// last serial: those after it are Metal 3's, and end by themselves.)
static void m4_wake(void)
{
    const u64 serial = atomic_load(&m4_serial), x = atomic_load(&m4_xval);
    if (m4_xev && m4_xev.signaledValue < x) m4_xev.signaledValue = x;
    const u64 shows = atomic_load(&m4_show_n);
    if (m4_show_to && m4_show_to.signaledValue < shows) m4_show_to.signaledValue = shows;
    if (m4_show_over && m4_show_over.signaledValue < shows) m4_show_over.signaledValue = shows;
    if (event && event.signaledValue < serial) event.signaledValue = serial;
    if (completion_word) {
        u64 seen = atomic_load(completion_word);
        while (seen < serial && !atomic_compare_exchange_weak(completion_word, &seen, serial)) {}
    }
}
// Metal 4 is left for good. `fault`: its queue is lost, and is not to be waited for. Without it what Metal 3 is given next waits
// until all that Metal 4 was given has ended, and no object that work reads is let go before (`m4_watch`).
static void m4_leave(int fault, const char *why)
{
    if (fault) atomic_store(&m4_fault, 1);
    if (atomic_exchange(&m4_on, 0)) {
        fprintf(stderr, "victory_metal: Metal 4: LEFT at %.1f s, frame %llu, the rest of the run is on Metal 3: %s\n", tl_now(), atomic_load(&present_no), why);
        m4_fell(M4_FELL_LEFT, why);
    }
    if (fault) m4_wake();
}

// For the "frame costs" line, since the start: waits for the whole queue; barriers that write shared memory back, those of them at an
// encoder's start; barriers that do not; encoders joined; fences waited for within an encoder.
static void m4_waits(u64 n[7])
{
    const u64 whole = atomic_load(&m4_n_whole), alias = atomic_load(&m4_n_alias), flushed = atomic_load(&m4_n_flushed), in = atomic_load(&m4_n_barriers), pass = atomic_load(&m4_n_pass);
    n[0] = whole;
    n[1] = alias + flushed + (m4_overlap() ? 0 : pass);
    n[2] = alias;
    n[3] = (in > flushed ? in - flushed : 0) + (m4_overlap() ? pass : 0);
    n[4] = atomic_load(&m4_n_joined);
    n[5] = atomic_load(&m4_n_within);
    n[6] = atomic_load(&m4_n_alias_pass);
}
// Every 5 s (on m4_fed): what is Metal 4's alone; the frame's costs are in the "frame costs" line of both paths (`fc_done`).
static void m4_say(void)
{
    static u64 at, presents, was[10];
    const u64 now = now_ns(), shown = atomic_load(&present_no);
    if (!at) { at = now; presents = shown; return; }
    if (now - at < 5000000000ull) return;
    const u64 all[10] = { atomic_load(&m4_n_buffers), atomic_load(&m4_n_compute), atomic_load(&m4_n_joined), atomic_load(&m4_n_render),
                         atomic_load(&m4_n_barriers), atomic_load(&m4_n_copy_barriers), atomic_load(&m4_ring_n), atomic_load(&m4_ring_ns), atomic_load(&m4_n_fx), atomic_load(&m4_n_far) };
    const double f = shown > presents ? (double)(shown - presents) : 1.0;
    u64 fells = 0;
    os_unfair_lock_lock(&m4_fells_lock);
    for (int i = 0; i < M4_FELLS; i++) fells += m4_fells[i].n;
    os_unfair_lock_unlock(&m4_fells_lock);
    fprintf(stderr, "victory_metal: Metal 4 (%.1f s, %llu presents), a frame: %.1f command buffers, %.1f compute and copy encoders (%.1f more joined to one), "
            "%.1f passes, %.1f barriers in encoders (%.1f between copies; copies that met one under another buffer with no barrier asked for: %llu, %llu since the start); %.2f upscalings by MetalFX inside; waits for a free command buffer %llu, %.1f ms in all; "
            "since the start %llu of %llu frames whole on Metal 4, %llu fallbacks\n",
            (double)(now - at) * 1e-9, shown - presents, (double)(all[0] - was[0]) / f, (double)(all[1] - was[1]) / f, (double)(all[2] - was[2]) / f,
            (double)(all[3] - was[3]) / f, (double)(all[4] - was[4]) / f, (double)(all[5] - was[5]) / f, all[9] - was[9], all[9], (double)(all[8] - was[8]) / f, all[6] - was[6], (double)(all[7] - was[7]) * 1e-6,
            atomic_load(&m4_frames_whole), atomic_load(&m4_frames), fells);
    wk_say();
    if (m4_early_ns()) {
        static u64 cut_was[4];
        const u64 cut[4] = { atomic_load(&m4_n_early), atomic_load(&m4_n_early_of), atomic_load(&m4_n_early_busy), atomic_load(&m4_n_early_full) };
        fprintf(stderr, "victory_metal: Metal 4: sent early (VICTORY_METAL4_EARLY, %.1f s, %llu presents), a frame: %.2f cuts in %.2f of the title's command buffers; not cut though it "
                "was time: at %.2f passes, for the GPU had work, at %llu in all, for no command buffer of the ring was free; tails dropped since the start: %llu\n", (double)(now - at) * 1e-9,
                shown - presents, (double)(cut[0] - cut_was[0]) / f, (double)(cut[1] - cut_was[1]) / f, (double)(cut[2] - cut_was[2]) / f, cut[3] - cut_was[3], atomic_load(&m4_n_early_lost));
        memcpy(cut_was, cut, sizeof cut_was);
    }
    memcpy(was, all, sizeof was);
    at = now;
    presents = shown;
}

// A fault of a Metal 4 command buffer (on m4_fed). The classes are WinMac's: the queue is lost, or a timeout; another
// buffer's victim counts for nothing.
static long m4_iogpu_code(NSError *e, int depth)
{
    if (!e || depth > 4) return 0;
    if ([e.domain isEqualToString:@"IOGPUCommandQueueErrorDomain"]) return (long)e.code;
    return m4_iogpu_code(e.userInfo[NSUnderlyingErrorKey], depth + 1);
}
static void m4_shows_let_go(void)
{
    const u64 shows = atomic_load(&m4_show_n);
    if (m4_show_over.signaledValue < shows) m4_show_over.signaledValue = shows;
}
API_AVAILABLE(macos(26.0))
// (`apart`: on the presents' queue. If that is lost, the title's still runs what it has and is waited for.)
static void m4_note_fault(NSError *e, u64 serial, const char *who, int apart)
{
    static _Atomic u64 said;
    static u64 at[M4_FAULTS], last;
    static unsigned n;
    const long code = (long)e.code, io = m4_iogpu_code(e, 0);
    if (atomic_fetch_add(&said, 1) < 16)
        fprintf(stderr, "victory_metal: Metal 4: %s (serial %llu) failed: %s code %ld, IOGPU %ld (%s)\n", who, serial, e.domain.UTF8String ?: "?", code, io,
                e.localizedDescription.UTF8String ?: "?");
    if (io == 5) return;
    atomic_store(&m4_mended, 1);
    if (!m4_halts() && !(apart && code == (long)MTL4CommandQueueErrorAccessRevoked)) return; // (a queue of presents that is lost shows no more)
    char why[360];
    #define M4_FAULT(what_) (snprintf(why, sizeof why, "%s: %s (serial %llu), %s code %ld, IOGPU %ld (%s)", (what_), who, serial, e.domain.UTF8String ?: "?", code, io, \
                                      e.localizedDescription.UTF8String ?: "?"), why)
    if (code == (long)MTL4CommandQueueErrorAccessRevoked) {
        if (!apart) {
            m4_leave(1, M4_FAULT("its queue was lost to a GPU fault"));
            return;
        }
        // (No present after it ends either: the title's work waits for none of them.)
        atomic_store(&m4_show_lost, 1);
        m4_shows_let_go();
        m4_leave(0, M4_FAULT("the presents' queue was lost to a GPU fault"));
        return;
    }
    // (WinMac holds the queue for lost at these, too. Here what it still runs is waited for.)
    if (io == 4 || io == 11 || io == 14) {
        m4_leave(0, M4_FAULT("a GPU fault"));
        return;
    }
    if (code != (long)MTL4CommandQueueErrorTimeout && io != 2 && io != 3) return;
    const u64 now = now_ns();
    if (last && now - last < 350000000ull) return;
    last = now;
    at[n++ % M4_FAULTS] = now;
    unsigned recent = 0;
    for (unsigned i = 0; i < (n < M4_FAULTS ? n : M4_FAULTS); i++) recent += now - at[i] <= 15000000000ull;
    if (recent >= 3) m4_leave(0, M4_FAULT("three GPU timeouts within 15 s, the last"));
    #undef M4_FAULT
}
// From the title's waits for a serial (the thread that waits for the ends comes by every 100 ms while anything is out): whether
// what Metal 4 was given ends. If nothing of it does for half of VICTORY_METAL4_WAIT_SECS, Metal 4 is left; Metal 3's work
// waits behind it. If nothing has at the end of that time either, the queue may still write into anything: the game is
// stopped, for there is no picture to be drawn over that. Once Metal 4 was left and all of its work has ended, the Metal 3
// queue is told so by the processor (a queue with a fault behind it may not signal).
static void m4_watch(void)
{
    if (!m4_q || atomic_load(&m4_fault)) return;
    static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
    static u64 seen, since, came;
    static int over;
    const u64 done = event.signaledValue, sent = atomic_load(&m4_serial), now = now_ns();
    const u64 limit = (u64)m4_wait_secs() * 1000000000ull;
    os_unfair_lock_lock(&lock);
    if (over) { os_unfair_lock_unlock(&lock); return; }
    // (Not come by for 2 s: nothing was out, or the Mac slept.)
    if (!since || done != seen || done >= sent || now - came > 2000000000ull) { seen = done; since = now; }
    came = now;
    const u64 stuck = now - since;
    if (done >= sent && !atomic_load(&m4_on) && !pthread_mutex_trylock(&submit_lock)) {
        // (Under the submit lock none is being encoded, so `m4_serial` is the last there will be.)
        if (event.signaledValue >= atomic_load(&m4_serial)) {
            if (m4_xev.signaledValue < m4_handed) m4_xev.signaledValue = m4_handed;
            m4_dirty = 0;
            m4_drained = over = 1;
            fprintf(stderr, "victory_metal: Metal 4: all it was given has ended (%.1f s); Metal 3 waits for it no more\n", tl_now());
        }
        pthread_mutex_unlock(&submit_lock);
    }
    // (The title's queue may stand behind a present whose drawable does not come. It is let go: at worst one picture shows a piece of the next.)
    const u64 shows = atomic_load(&m4_show_waited);
    if (stuck > 2000000000ull && m4_show_over.signaledValue < shows) {
        fprintf(stderr, "victory_metal: Metal 4: at %.1f s the title's work has waited 2 s for present %llu, whose drawable has not come; it waits no more\n", tl_now(), shows);
        m4_show_over.signaledValue = shows;
        since = now;
        os_unfair_lock_unlock(&lock);
        return;
    }
    os_unfair_lock_unlock(&lock);
    if (stuck > limit) {
        fprintf(stderr, "victory_metal: Metal 4: STOPPED at %.1f s: the GPU finished none of what the Metal 4 queue was given for %d s (serial %llu of %llu). It may still be "
                "writing, so nothing can be drawn after it: the game is ended here. Without VICTORY_METAL4_CMD=1 it runs on Metal 3\n",
                tl_now(), m4_wait_secs(), done, sent);
        ORDER_ENDS();
        m4_total();
        fflush(stderr);
        fflush(stdout);
        _exit(70);
    }
    if (stuck > limit / 2) m4_leave(0, "the GPU finished none of its command buffers for half of VICTORY_METAL4_WAIT_SECS");
}

// What the title's queue is given next may draw over what a present reads. A title draws into a picture again only after a later one
// was presented, so its work waits for the present before the last, done long since; and for the last one itself where that may not hold
// (`m4_show_all`: the same texture twice, one that shares its memory, the frame generator's ring of two) or `all`.
API_AVAILABLE(macos(26.0))
static void m4_after_shows(int all)
{
    const u64 n = atomic_load(&m4_show_n);
    if (!n) return;
    const int hold = atomic_exchange(&m4_show_hold, 0);
    const u64 v = all || hold || m4_show_all ? n : n - 1;
    if (v <= atomic_load(&m4_show_waited)) return;
    [(id<MTL4CommandQueue>)m4_q waitForEvent:m4_show_over value:v];
    atomic_store(&m4_show_waited, v);
}
static const void *m4_base(id<MTLTexture> t)
{
    while (t.parentTexture) t = t.parentTexture;
    return (__bridge const void *)t;
}
static int m4_show_reads(struct m4_shown *s, const void *t)
{
    for (int i = 0; i < M4_SHOWS; i++) if (atomic_load(&s->t[i]) == t) return 1;
    return 0;
}
static char m4_place_key; // (its address is the key: the bytes a texture placed in the shared heap takes)
static void m4_show_read(id<MTLTexture> t)
{
    if (!t) return;
    const void *const base = m4_base(t);
    if (objc_getAssociatedObject((__bridge id)base, &m4_place_key)) m4_show_is.full = 1;
    if (m4_show_reads(&m4_show_is, base)) return;
    if (m4_show_is.n == M4_SHOWS) m4_show_is.full = 1;
    else atomic_store(&m4_show_is.t[m4_show_is.n++], base);
}
// One is encoded (under submit_lock): whether what comes next is to wait for it.
static void m4_show_sent(void)
{
    // (With VICTORY_FRAMEGEN_READY its pictures are not shown here, and the ring is written only where nothing reads it.)
    m4_show_all = m4_show_is.full || (fg_mode() != 0 && !fg_ready_on());
    for (int i = 0; i < m4_show_is.n; i++) if (m4_show_reads(&m4_show_was, atomic_load(&m4_show_is.t[i]))) m4_show_all = 1;
    static int said;
    if (m4_show_all && !said++) fprintf(stderr, "victory_metal: Metal 4: what follows a present waits for it (the frame generator, one texture shown twice in a row, or one that shares its memory)\n");
    for (int i = 0; i < M4_SHOWS; i++) {
        atomic_store(&m4_show_was.t[i], i < m4_show_is.n ? atomic_load(&m4_show_is.t[i]) : NULL);
        atomic_store(&m4_show_is.t[i], NULL);
    }
    m4_show_is.n = m4_show_is.full = 0;
}
// An object is let go once the title's next serial has ended: that serial is to come after a present that reads it.
static void m4_let_go(id object)
{
    if (!atomic_load_explicit(&m4_show_n, memory_order_relaxed) || ![object conformsToProtocol:@protocol(MTLTexture)]) return;
    if (m4_show_reads(&m4_show_was, m4_base((id<MTLTexture>)object))) atomic_store(&m4_show_hold, 1);
}

// The Metal 3 queue's side of the order, all under submit_lock. `m4_to_m3`: a command buffer just made waits for all Metal 4
// was given; before its first encoder. `m4_from_m3`: what Metal 4 is given next waits for it; right before its commit.
static void m4_to_m3(id<MTLCommandBuffer> c)
{
    if (!m4_q || !c) return;
    if (m4_drained) return;
    static int after; // the first of Metal 3 since Metal 4 was left: what was noted of its fences and history was Metal 4's
    if (!after && !atomic_load(&m4_on)) {
        after = 1;
        pfence_armed[0] = pfence_armed[1] = 0;
        if (cqa_on) cqa_need[0] = cqa_need[1] = 1;
        up_last = NULL;
    }
    if (@available(macOS 26.0, *)) {
        if (m4_dirty) {
            m4_dirty = 0;
            if (!atomic_load(&m4_fault)) m4_after_shows(1);
            m4_handed = atomic_fetch_add(&m4_xval, 1) + 1;
            if (!atomic_load(&m4_fault)) [(id<MTL4CommandQueue>)m4_q signalEvent:m4_xev value:m4_handed];
        }
        if (atomic_load(&m4_fault)) m4_wake();
        if (m4_handed) [c encodeWaitForEvent:m4_xev value:m4_handed];
    }
}
static void m4_from_m3(id<MTLCommandBuffer> c, int kind, const char *what)
{
    fc_sending(c, FC_OTHER);
    if (!atomic_load(&m4_on) || !c) return;
    m4_fell(kind, what);
    const u64 v = atomic_fetch_add(&m4_xval, 1) + 1;
    [c encodeSignalEvent:m4_xev value:v];
    m4_due = v;
    on_done(c, ^(id<MTLCommandBuffer> done) {
        if (m4_xev.signaledValue < v) m4_xev.signaledValue = v; // (one that failed may have signalled nothing)
    });
}

// The open Metal 4 encoders (one command buffer is encoded at a time, under submit_lock). `m4_c`: the compute encoder stays
// open when a dispatch or copy encoder of `submit` ends; the next of either goes on in it behind a barrier. `waited`,
// `updates`: the fences it waited for, and is to update at its end, as bits; `ran`: the stages with work since the last
// barrier; `after`: those the next command is to wait for.
static struct {
    __strong id held;
    __unsafe_unretained id enc; // id<MTL4ComputeCommandEncoder>
    unsigned waited, updates;
    NSUInteger ran, after; // MTLStages (a type of macOS 26, and this stands outside of any check for it)
    int alias;
} m4_c;
static struct {
    __strong id held;
    __unsafe_unretained id enc; // id<MTL4RenderCommandEncoder>
    unsigned tables;            // the argument tables it was given, as bits
    int updated;
} m4_r;
static int m4_whole;             // the next encoder waits for the whole queue (after Metal 3's work, after a fault)
static __unsafe_unretained id m4_cb; // the open id<MTL4CommandBuffer>
static int m4_cur = -1;          // its slot
static int m4_bad;               // it cannot be sent
static u64 m4_base_c[M4_BUFS_C], m4_base_r[4][M4_BUFS_R]; // the bound buffers' addresses, for the calls that move an offset alone

// The memory textures share (VICTORY_METAL_ALIAS_SHARE: the title's targets lie over each other in one placement heap). With
// OVERLAP an encoder waits for the one before it by a fence, and Apple says of a fence only that work comes after work, nothing of
// caches: what an encoder left in one for a texture could go out over another texture that has its place by then. So a barrier
// that writes them back (MTL4VisibilityOptionResourceAlias) stands where the place may have gone from one texture to another, and
// nowhere else, right behind the wait for `fence` and before the same stages: who waits for `fence` waits already for the
// kernels, copies and pixels before it, so it holds back nothing more, and an encoder that does not wait for it (the pulled draws' kernels, `prep_gonly`)
// is given none and leaves it to the next. That is (`m4_owe`):
//   EDGE     at the first encoder of a command buffer (what VICTORY_METAL_BARRIER_LATE left out at the end of the one before);
//   TENANT   before a pass that draws into a place another texture was drawn into last (`m4_tenant`);
//   KERNELS  before a pass after kernels or copies, DRAWS before those after a pass: what a kernel writes is not seen here
//            (its textures are in the title's descriptor heaps), so any may have taken a place over.
// Not seen, and with no barrier: a place taken over by what a pixel program writes through a descriptor, between two passes.
//   FX       behind MetalFX, with VICTORY_METAL4_FIT, whether memory is shared or not: Apple does not say which stages it runs in;
//   READ     before it, so too: it reads the title's targets.
enum { M4_OWE_EDGE = 1, M4_OWE_TENANT = 2, M4_OWE_KERNELS = 4, M4_OWE_DRAWS = 8, M4_OWE_FX = 16, M4_OWE_READ = 32, M4_TENANTS = 128 };
static _Atomic int m4_pool;     // 1: a texture lies in such a heap; 2: one a kernel may write does
static _Atomic int m4_pool_new; // one was placed since the last look
static unsigned m4_owe;
static int m4_ours;             // the open command buffer is ours (a present, the frame generator's): the title's next one is still owed what it is
static int m4_alias_off;        // (alias_test alone: by the fences only)
static struct { const void *heap, *t; u64 lo, hi; } m4_tenant[M4_TENANTS];
static int m4_tenants;
static void m4_placed(id<MTLTexture> t, u64 bytes)
{
    objc_setAssociatedObject(t, &m4_place_key, @(bytes), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    atomic_fetch_or(&m4_pool, t.usage & MTLTextureUsageShaderWrite ? 3 : 1);
    atomic_store(&m4_pool_new, 1);
}
static int m4_shares(void) { return atomic_load_explicit(&m4_pool, memory_order_relaxed) && !m4_alias_off; }
// A pass of the title's is about to draw into `t`.
static void m4_tenant_draws(id<MTLTexture> t)
{
    if (!t || !atomic_load_explicit(&m4_pool, memory_order_relaxed)) return;
    // (An address of a texture let go may be another's now.)
    if (atomic_exchange(&m4_pool_new, 0)) { m4_tenants = 0; m4_owe |= M4_OWE_TENANT; }
    while (t.parentTexture) t = t.parentTexture;
    NSNumber *bytes = objc_getAssociatedObject(t, &m4_place_key);
    if (!bytes) return;
    const void *const heap = (__bridge const void *)t.heap, *const me = (__bridge const void *)t;
    const u64 lo = t.heapOffset, hi = lo + bytes.unsignedLongLongValue;
    for (int i = 0; i < m4_tenants; i++) {
        if (m4_tenant[i].t == me) return;
        if (m4_tenant[i].heap != heap || m4_tenant[i].lo >= hi || lo >= m4_tenant[i].hi) continue;
        m4_owe |= M4_OWE_TENANT;
        m4_tenant[i--] = m4_tenant[--m4_tenants];
    }
    if (m4_tenants == M4_TENANTS) { m4_tenants = 0; m4_owe |= M4_OWE_TENANT; }
    m4_tenant[m4_tenants].heap = heap;
    m4_tenant[m4_tenants].t = me;
    m4_tenant[m4_tenants].lo = lo;
    m4_tenant[m4_tenants++].hi = hi;
}
// Right behind the wait for `fence` of an encoder, whose stages `before` waited.
API_AVAILABLE(macos(26.0))
static void m4_alias_barrier(id<MTL4CommandEncoder> e, MTLStages before, int kernels)
{
    const unsigned shared = m4_shares() ? M4_OWE_EDGE | M4_OWE_TENANT | (kernels ? M4_OWE_DRAWS : M4_OWE_KERNELS) : 0;
    if (!m4_overlap() || !(m4_owe & (shared | M4_OWE_FX | M4_OWE_READ))) return;
    [e barrierAfterQueueStages:m4_owe & M4_OWE_FX ? MTLStageAll : M4_WORK_STAGES beforeStages:before visibilityOptions:M4_FLUSH_ALL];
    atomic_fetch_add_explicit(&m4_n_alias, 1, memory_order_relaxed);
    if (!kernels) atomic_fetch_add_explicit(&m4_n_alias_pass, 1, memory_order_relaxed);
    if (!m4_ours) m4_owe = 0;
}

// Where in the command buffer being encoded: its passes and compute encoders so far, and the last pass's targets.
static struct { unsigned passes, computes, w, h; NSUInteger colour, depth; } m4_at;
static char m4_why[360]; // what the command buffer cannot be sent for (`m4_bad`)
static void m4_unknown(const char *what)
{
    if (m4_bad) return;
    m4_bad = 1;
    if (m4_r.enc) snprintf(m4_why, sizeof m4_why, "%s, in render pass %u of the command buffer (%ux%u, colour format %lu, depth format %lu)", what, m4_at.passes, m4_at.w, m4_at.h,
                           (unsigned long)m4_at.colour, (unsigned long)m4_at.depth);
    else snprintf(m4_why, sizeof m4_why, "%s, %s of the command buffer (compute encoder %u, after render pass %u)", what, m4_c.enc ? "in a compute or copy encoder" : "between encoders",
                  m4_at.computes, m4_at.passes);
    fprintf(stderr, "victory_metal: Metal 4: NOT KNOWN HERE: frame %llu: %s; the command buffer is encoded again on Metal 3\n", atomic_load(&present_no), m4_why);
}
static unsigned m4_fence_bit(id<MTLFence> f)
{
    if (!m4_overlap()) return 1;
    const id<MTLFence> of[M4_FENCES] = { fence, gfence, cfence, pfence[0], pfence[1] };
    for (int i = 0; i < M4_FENCES; i++) if (f && f == of[i]) return 1u << i;
    m4_unknown("a fence");
    return 1;
}
// (By the object: none that a command buffer names is let go while it is encoded, so no other can have its place; each command
// buffer begins with none known.)
struct m4_known { const void *b; u64 at, length; };
static struct m4_known m4_known[16];
static inline struct m4_known m4_know(__unsafe_unretained id<MTLBuffer> b)
{
    if (!m4_lean()) return (struct m4_known){ (__bridge const void *)b, b.gpuAddress, b.length };
    const uintptr_t w = (uintptr_t)(__bridge const void *)b;
    struct m4_known *const k = &m4_known[(w >> 4 ^ w >> 9) & 15];
    if (!b || k->b != (const void *)w) *k = (struct m4_known){ (const void *)w, b.gpuAddress, b.length };
    return *k;
}
// The copies since the last barrier that covers copies, by what they read and wrote: Metal 4 runs copies of an encoder side
// by side, Metal 3 one after another. Full, or a texture over a buffer: a barrier. The title's memory is wrapped in pieces, and
// what goes over a piece's edge once more in a buffer of its own: the same bytes lie under two buffers, at two addresses of the
// GPU's. So stretches are compared by where the title has them too (`buffer_place`; 0: memory of the GPU's alone), as `copies_meet` does.
struct m4_span { u64 lo, hi, place; };
static struct { struct m4_span of; int wrote; } m4_seen_b[M4_SEEN];
static struct { const void *t; u64 at; int wrote; } m4_seen_t[M4_SEEN];
static int m4_seen_bn, m4_seen_tn;
static void m4_seen_none(void) { m4_seen_bn = m4_seen_tn = 0; }
static struct m4_span m4_span_of(id<MTLBuffer> b, u64 offset, u64 bytes)
{
    const u64 place = buffer_place(b);
    return (struct m4_span){ b.gpuAddress + offset, b.gpuAddress + offset + bytes, place ? place + offset : 0 };
}
static int m4_meets_b(struct m4_span s, int wrote)
{
    if (m4_seen_bn == M4_SEEN) return 1;
    for (int i = 0; i < m4_seen_bn; i++) {
        const struct m4_span *const o = &m4_seen_b[i].of;
        if (!wrote && !m4_seen_b[i].wrote) continue;
        if (s.lo < o->hi && o->lo < s.hi) return 1;
        if (s.place && o->place && s.place < o->place + (o->hi - o->lo) && o->place < s.place + (s.hi - s.lo)) {
            // (Counted where no barrier is due before this copy anyway: on Metal 3 nothing would order the two.)
            if (!(m4_c.after & MTLStageBlit)) atomic_fetch_add_explicit(&m4_n_far, 1, memory_order_relaxed);
            return 1;
        }
    }
    return 0;
}
static u64 m4_far(void) { return atomic_load(&m4_n_far); }
struct m4_level { const void *t; u64 at; int odd; };
static struct m4_level m4_level_of(id<MTLTexture> t, NSUInteger slice, NSUInteger level)
{
    __unsafe_unretained id<MTLTexture> top = t;
    while (top.parentTexture) {
        slice += top.parentRelativeSlice;
        level += top.parentRelativeLevel;
        top = top.parentTexture;
    }
    return (struct m4_level){ (__bridge const void *)top, (u64)slice << 32 | level, top.buffer != nil };
}
static int m4_meets_t(struct m4_level l, int wrote)
{
    if (l.odd || m4_seen_tn == M4_SEEN) return 1;
    for (int i = 0; i < m4_seen_tn; i++)
        if ((wrote || m4_seen_t[i].wrote) && m4_seen_t[i].t == l.t && m4_seen_t[i].at == l.at) return 1;
    return 0;
}

API_AVAILABLE(macos(26.0))
static void m4_compute_ends(void)
{
    __unsafe_unretained id<MTL4ComputeCommandEncoder> e = m4_c.enc;
    if (!e) return;
    for (int i = 0; i < M4_FENCES; i++) if (m4_c.updates >> i & 1) [e updateFence:m4_fence[i] afterEncoderStages:M4_CE_STAGES];
    [e endEncoding];
    if (m4_c.waited & 1) m4_owe |= M4_OWE_KERNELS;
    m4_c.enc = nil;
    m4_c.held = nil;
}
// What an encoder begins with: the whole queue's work before it, where that is asked for.
// (Without VICTORY_METAL4_OVERLAP always, and with the caches of memory that textures share: a fence alone says nothing of those.)
static int m4_whole_due(void)
{
    const int due = atomic_exchange(&m4_mended, 0) || m4_whole || !m4_overlap();
    m4_whole = 0;
    if (!due) return 0;
    atomic_fetch_add_explicit(&m4_n_whole, 1, memory_order_relaxed);
    if (!m4_ours) m4_owe = 0;
    return 1;
}
// The compute encoder for an encoder of `submit` that waits for the fences `waits`: the open one, or a new one.
API_AVAILABLE(macos(26.0))
static void m4_compute_begins(unsigned waits)
{
    if (m4_c.enc && !(waits & ~(m4_c.waited | m4_c.updates))) {
        if (!m4_fit() || (waits & m4_c.updates)) {
            m4_c.after |= m4_c.ran;
            m4_c.alias = !m4_alias_off;
        }
        atomic_fetch_add_explicit(&m4_n_joined, 1, memory_order_relaxed);
        return;
    }
    m4_compute_ends();
    id<MTL4ComputeCommandEncoder> e = [(id<MTL4CommandBuffer>)m4_cb computeCommandEncoder];
    if (!e) { m4_unknown("no compute encoder was given"); return; }
    atomic_fetch_add_explicit(&m4_n_compute, 1, memory_order_relaxed);
    m4_c.held = e;
    m4_c.enc = e;
    m4_at.computes++;
    m4_c.waited = waits;
    m4_c.updates = 0;
    m4_c.ran = m4_c.after = 0;
    m4_c.alias = 0;
    m4_seen_none();
    [e setArgumentTable:(id<MTL4ArgumentTable>)m4_at_c];
    for (int i = 0; i < M4_FENCES; i++) if (waits >> i & 1) [e waitForFence:m4_fence[i] beforeEncoderStages:M4_CE_STAGES];
    if (m4_whole_due()) [e barrierAfterQueueStages:MTLStageAll beforeStages:M4_CE_STAGES visibilityOptions:M4_FLUSH_ALL];
    else if (waits & 1) m4_alias_barrier(e, M4_CE_STAGES, 1);
}
// Right before a command of stage `s`: the barrier that is due.
API_AVAILABLE(macos(26.0))
static void m4_before(MTLStages s)
{
    const MTLStages after = m4_c.after & m4_c.ran;
    if (after) {
        // (Between two dispatches of one encoder a place may change hands too, where kernels write into the shared heap.)
        const int flush = m4_c.alias || !m4_overlap() || (!m4_fit() && m4_shares() && (atomic_load_explicit(&m4_pool, memory_order_relaxed) & 2));
        [(id<MTL4ComputeCommandEncoder>)m4_c.enc barrierAfterEncoderStages:after beforeEncoderStages:M4_CE_STAGES
                                                         visibilityOptions:flush ? M4_FLUSH_ALL : MTL4VisibilityOptionDevice];
        if (flush) atomic_fetch_add_explicit(&m4_n_flushed, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&m4_n_barriers, 1, memory_order_relaxed);
        m4_c.ran &= ~after;
        if (after & MTLStageBlit) m4_seen_none();
    }
    m4_c.after = 0;
    m4_c.alias = 0;
    m4_c.ran |= s;
}
// `len` bytes for a table's place: their address in the slot's buffer.
static u64 m4_bytes(const void *bytes, NSUInteger len)
{
    if (m4_cur < 0) { m4_unknown("bytes with no command buffer open"); return 0; }
    struct m4_slot *s = &m4_ring[m4_cur];
    const u64 need = (len + 15) & ~15ull;
    if (s->used + need > s->bytes.length) {
        id<MTLBuffer> more = lg_buffer(LG_SCRATCH, 2 * s->bytes.length + need, MTLResourceStorageModeShared | MTLResourceHazardTrackingModeUntracked);
        if (!more) { m4_unknown("no memory for a command buffer's bytes"); return s->bytes.gpuAddress; }
        lg_sub(LG_SCRATCH, s->bytes);
        retire(s->bytes); // (this command buffer still names it)
        s->bytes = more;
        s->used = 0;
    }
    const u64 at = s->used;
    memcpy((uint8_t *)s->bytes.contents + at, bytes, len);
    s->used += need;
    return s->bytes.gpuAddress + at;
}

// A call these objects do not answer: said, and the command buffer is not sent. Its value is zero.
static NSMethodSignature *m4_signature(Protocol *p, SEL s)
{
    struct objc_method_description d = protocol_getMethodDescription(p, s, YES, YES);
    if (!d.types) d = protocol_getMethodDescription(p, s, NO, YES);
    return d.types ? [NSMethodSignature signatureWithObjCTypes:d.types] : nil;
}
static void m4_answers_none(NSInvocation *i)
{
    const NSUInteger n = i.methodSignature.methodReturnLength;
    if (n) {
        void *none = calloc(1, n);
        [i setReturnValue:none];
        free(none);
    }
}
static void m4_forward(NSInvocation *i, const char *who)
{
    char what[256];
    snprintf(what, sizeof what, "-[%s %s]", who, sel_getName(i.selector));
    m4_unknown(what);
    m4_answers_none(i);
}
#define M4_NOT_KNOWN(protocol_, who_) \
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s { return m4_signature(@protocol(protocol_), s) ?: [super methodSignatureForSelector:s]; } \
- (void)forwardInvocation:(NSInvocation *)i { m4_forward(i, who_); }

// (What the calls of these encoders are given, their caller holds until they return: `__unsafe_unretained` spares each draw, dispatch and
// binding a retain and a release of every buffer it names.)
// `submit`'s compute encoder. One object for all of them: one is open at a time.
API_AVAILABLE(macos(26.0))
@interface VictoryM4Compute : NSObject {
@public
    unsigned waits, updates;
    int begun, serial;
}
@end
@implementation VictoryM4Compute
M4_NOT_KNOWN(MTLComputeCommandEncoder, "MTLComputeCommandEncoder")
- (void)begin
{
    if (begun) return;
    begun = 1;
    m4_compute_begins(waits);
}
// (A function, not a method: before every kernel.)
API_AVAILABLE(macos(26.0))
static inline void m4_kernel_due(__unsafe_unretained VictoryM4Compute *c)
{
    if (!c->begun) [c begin];
    if (m4_c.after || m4_c.alias) m4_before(MTLStageDispatch);
    else m4_c.ran |= MTLStageDispatch; // (all that is left of it when no barrier is due)
    if (c->serial) m4_c.after |= MTLStageDispatch;
}
// The two calls `submit` makes for thousands of kernels a frame, for it to make without a message (`M4_OR`); `c` is its encoder, this
// object. (Never but on Metal 4, so not asked again of the system's version.)
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
static void m4_kernel_offset(NSUInteger offset, NSUInteger i)
{
    if (i >= M4_BUFS_C) { m4_unknown("a compute buffer's place past the table"); return; }
    [(id<MTL4ArgumentTable>)m4_at_c setAddress:m4_base_c[i] + offset atIndex:i];
}
static void m4_kernel_at(__unsafe_unretained id c, __unsafe_unretained id<MTLBuffer> b, NSUInteger offset, MTLSize threads)
{
    if (!c) return; // (as a message to none)
    m4_check(b);
    m4_kernel_due((VictoryM4Compute *)c);
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc dispatchThreadgroupsWithIndirectBuffer:m4_know(b).at + offset threadsPerThreadgroup:threads];
}
#pragma clang diagnostic pop
// (The pulled draws' kernels wait for a pass's vertex stage in the encoder of their prep, after its work: Metal 4 has a wait hold
// what is encoded after it alone, so with OVERLAP it stands where it is asked for, and no other work is waited for. The pass that
// updates the fence was encoded before this encoder. Without OVERLAP there is one fence, which every encoder waited for already.)
- (void)waitForFence:(id<MTLFence>)f
{
    const unsigned bit = m4_fence_bit(f);
    if (begun && (bit & ~m4_c.waited)) {
        for (int i = 0; i < M4_FENCES; i++) if (bit >> i & 1) [(id<MTL4ComputeCommandEncoder>)m4_c.enc waitForFence:m4_fence[i] beforeEncoderStages:M4_CE_STAGES];
        if (bit & m4_c.updates) m4_c.after |= m4_c.ran; // (what updates it is in this very encoder: a barrier)
        m4_c.waited |= bit;
        atomic_fetch_add_explicit(&m4_n_within, 1, memory_order_relaxed);
    }
    waits |= bit;
}
- (void)updateFence:(id<MTLFence>)f { updates |= m4_fence_bit(f); }
- (void)endEncoding { [self begin]; m4_c.updates |= updates; }
- (void)setLabel:(NSString *)label { (void)label; }
- (void)insertDebugSignpost:(NSString *)s { [self begin]; [(id<MTL4ComputeCommandEncoder>)m4_c.enc insertDebugSignpost:s]; }
- (void)useResource:(__unsafe_unretained id<MTLResource>)r usage:(MTLResourceUsage)u { (void)u; m4_check(r); }
- (void)memoryBarrierWithScope:(MTLBarrierScope)scope { (void)scope; if (!begun) [self begin]; m4_c.after |= MTLStageDispatch; }
- (void)memoryBarrierWithResources:(const id<MTLResource> *)r count:(NSUInteger)n { (void)r; (void)n; [self begin]; m4_c.after |= MTLStageDispatch; }
- (void)setComputePipelineState:(__unsafe_unretained id<MTLComputePipelineState>)p { if (!begun) [self begin]; if (pw_on()) pw_used((u64)(uintptr_t)(__bridge void *)p); [(id<MTL4ComputeCommandEncoder>)m4_c.enc setComputePipelineState:p]; }
- (void)setBuffer:(__unsafe_unretained id<MTLBuffer>)b offset:(NSUInteger)offset atIndex:(NSUInteger)i
{
    if (i >= M4_BUFS_C) { m4_unknown("a compute buffer's place past the table"); return; }
    m4_check(b);
    m4_base_c[i] = m4_know(b).at;
    [(id<MTL4ArgumentTable>)m4_at_c setAddress:b ? m4_base_c[i] + offset : 0 atIndex:i];
}
- (void)setBufferOffset:(NSUInteger)offset atIndex:(NSUInteger)i { m4_kernel_offset(offset, i); }
- (void)setBytes:(const void *)bytes length:(NSUInteger)len atIndex:(NSUInteger)i
{
    if (i >= M4_BUFS_C) { m4_unknown("a compute buffer's place past the table"); return; }
    m4_base_c[i] = m4_bytes(bytes, len);
    [(id<MTL4ArgumentTable>)m4_at_c setAddress:m4_base_c[i] atIndex:i];
}
- (void)setTexture:(__unsafe_unretained id<MTLTexture>)t atIndex:(NSUInteger)i
{
    if (i >= M4_TEXS_C) { m4_unknown("a compute texture's place past the table"); return; }
    m4_check(t);
    [(id<MTL4ArgumentTable>)m4_at_c setTexture:t ? t.gpuResourceID : (MTLResourceID){0} atIndex:i];
}
- (void)dispatchThreadgroups:(MTLSize)groups threadsPerThreadgroup:(MTLSize)threads
{
    m4_kernel_due(self);
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc dispatchThreadgroups:groups threadsPerThreadgroup:threads];
}
- (void)dispatchThreads:(MTLSize)all threadsPerThreadgroup:(MTLSize)threads
{
    m4_kernel_due(self);
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc dispatchThreads:all threadsPerThreadgroup:threads];
}
- (void)dispatchThreadgroupsWithIndirectBuffer:(__unsafe_unretained id<MTLBuffer>)b indirectBufferOffset:(NSUInteger)offset threadsPerThreadgroup:(MTLSize)threads { m4_kernel_at(self, b, offset, threads); }
@end

// `submit`'s copy encoder.
API_AVAILABLE(macos(26.0))
@interface VictoryM4Blit : NSObject {
@public
    unsigned waits, updates;
    int begun;
}
@end
@implementation VictoryM4Blit
M4_NOT_KNOWN(MTLBlitCommandEncoder, "MTLBlitCommandEncoder")
- (void)begin
{
    if (begun) return;
    begun = 1;
    m4_compute_begins(waits);
}
// Before a copy that `meets` one since the last barrier; what is recorded after it is of the copy itself.
- (void)before:(int)meets
{
    if (meets) {
        m4_c.after |= MTLStageBlit;
        // (They may meet under two buffers, at two addresses of the GPU's; and the barrier ends what is known of the copies before
        // it, one under another address among them: shared memory is written back at each, with VICTORY_METAL4_FIT too.)
        m4_c.alias = 1;
        if (m4_c.ran & MTLStageBlit) atomic_fetch_add_explicit(&m4_n_copy_barriers, 1, memory_order_relaxed);
    }
    m4_before(MTLStageBlit);
    if (meets) m4_seen_none();
}
- (void)span:(struct m4_span)s wrote:(int)wrote
{
    if (m4_seen_bn < M4_SEEN) { m4_seen_b[m4_seen_bn].of = s; m4_seen_b[m4_seen_bn++].wrote = wrote; }
}
- (void)level:(struct m4_level)l wrote:(int)wrote
{
    if (l.odd) m4_seen_tn = m4_seen_bn = M4_SEEN; // (what comes next waits)
    else if (m4_seen_tn < M4_SEEN) { m4_seen_t[m4_seen_tn].t = l.t; m4_seen_t[m4_seen_tn].at = l.at; m4_seen_t[m4_seen_tn++].wrote = wrote; }
}
// The bytes a copy between a buffer and a texture reaches in the buffer: too many rather than too few.
static u64 m4_reach(id<MTLBuffer> b, NSUInteger offset, NSUInteger row, NSUInteger image, MTLSize size)
{
    const u64 one = image > row * size.height ? image : row * size.height, all = one * (size.depth ? size.depth : 1);
    return all && offset + all < b.length ? all : b.length - offset;
}
- (void)waitForFence:(id<MTLFence>)f { waits |= m4_fence_bit(f); if (begun) m4_unknown("a fence waited for in the middle of an encoder"); }
- (void)updateFence:(id<MTLFence>)f { updates |= m4_fence_bit(f); }
- (void)endEncoding { [self begin]; m4_c.updates |= updates; }
- (void)setLabel:(NSString *)label { (void)label; }
- (void)insertDebugSignpost:(NSString *)s { [self begin]; [(id<MTL4ComputeCommandEncoder>)m4_c.enc insertDebugSignpost:s]; }
- (void)fillBuffer:(id<MTLBuffer>)b range:(NSRange)range value:(uint8_t)value
{
    [self begin];
    m4_check(b);
    const struct m4_span s = m4_span_of(b, range.location, range.length);
    [self before:m4_meets_b(s, 1)];
    [self span:s wrote:1];
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc fillBuffer:b range:range value:value];
}
- (void)copyFromBuffer:(id<MTLBuffer>)from sourceOffset:(NSUInteger)at toBuffer:(id<MTLBuffer>)to destinationOffset:(NSUInteger)into size:(NSUInteger)size
{
    [self begin];
    m4_check(from);
    m4_check(to);
    const struct m4_span r = m4_span_of(from, at, size), w = m4_span_of(to, into, size);
    [self before:m4_meets_b(r, 0) || m4_meets_b(w, 1)];
    [self span:r wrote:0];
    [self span:w wrote:1];
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc copyFromBuffer:from sourceOffset:at toBuffer:to destinationOffset:into size:size];
}
- (void)copyFromBuffer:(id<MTLBuffer>)from sourceOffset:(NSUInteger)at sourceBytesPerRow:(NSUInteger)row sourceBytesPerImage:(NSUInteger)image sourceSize:(MTLSize)size
             toTexture:(id<MTLTexture>)to destinationSlice:(NSUInteger)slice destinationLevel:(NSUInteger)level destinationOrigin:(MTLOrigin)origin
               options:(MTLBlitOption)options
{
    [self begin];
    m4_check(from);
    m4_check(to);
    const struct m4_span s = m4_span_of(from, at, m4_reach(from, at, row, image, size));
    const struct m4_level l = m4_level_of(to, slice, level);
    [self before:m4_meets_b(s, 0) || m4_meets_t(l, 1)];
    [self span:s wrote:0];
    [self level:l wrote:1];
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc copyFromBuffer:from sourceOffset:at sourceBytesPerRow:row sourceBytesPerImage:image sourceSize:size
                                                  toTexture:to destinationSlice:slice destinationLevel:level destinationOrigin:origin options:options];
}
- (void)copyFromBuffer:(id<MTLBuffer>)from sourceOffset:(NSUInteger)at sourceBytesPerRow:(NSUInteger)row sourceBytesPerImage:(NSUInteger)image sourceSize:(MTLSize)size
             toTexture:(id<MTLTexture>)to destinationSlice:(NSUInteger)slice destinationLevel:(NSUInteger)level destinationOrigin:(MTLOrigin)origin
{
    [self copyFromBuffer:from sourceOffset:at sourceBytesPerRow:row sourceBytesPerImage:image sourceSize:size
               toTexture:to destinationSlice:slice destinationLevel:level destinationOrigin:origin options:MTLBlitOptionNone];
}
- (void)copyFromTexture:(id<MTLTexture>)from sourceSlice:(NSUInteger)slice sourceLevel:(NSUInteger)level sourceOrigin:(MTLOrigin)origin sourceSize:(MTLSize)size
               toBuffer:(id<MTLBuffer>)to destinationOffset:(NSUInteger)into destinationBytesPerRow:(NSUInteger)row destinationBytesPerImage:(NSUInteger)image
                options:(MTLBlitOption)options
{
    [self begin];
    m4_check(from);
    m4_check(to);
    const struct m4_span s = m4_span_of(to, into, m4_reach(to, into, row, image, size));
    const struct m4_level l = m4_level_of(from, slice, level);
    [self before:m4_meets_t(l, 0) || m4_meets_b(s, 1)];
    [self level:l wrote:0];
    [self span:s wrote:1];
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc copyFromTexture:from sourceSlice:slice sourceLevel:level sourceOrigin:origin sourceSize:size
                                                    toBuffer:to destinationOffset:into destinationBytesPerRow:row destinationBytesPerImage:image options:options];
}
- (void)copyFromTexture:(id<MTLTexture>)from sourceSlice:(NSUInteger)slice sourceLevel:(NSUInteger)level sourceOrigin:(MTLOrigin)origin sourceSize:(MTLSize)size
               toBuffer:(id<MTLBuffer>)to destinationOffset:(NSUInteger)into destinationBytesPerRow:(NSUInteger)row destinationBytesPerImage:(NSUInteger)image
{
    [self copyFromTexture:from sourceSlice:slice sourceLevel:level sourceOrigin:origin sourceSize:size
                 toBuffer:to destinationOffset:into destinationBytesPerRow:row destinationBytesPerImage:image options:MTLBlitOptionNone];
}
- (void)copyFromTexture:(id<MTLTexture>)from sourceSlice:(NSUInteger)slice sourceLevel:(NSUInteger)level sourceOrigin:(MTLOrigin)origin sourceSize:(MTLSize)size
              toTexture:(id<MTLTexture>)to destinationSlice:(NSUInteger)to_slice destinationLevel:(NSUInteger)to_level destinationOrigin:(MTLOrigin)to_origin
{
    [self begin];
    m4_check(from);
    m4_check(to);
    const struct m4_level r = m4_level_of(from, slice, level), w = m4_level_of(to, to_slice, to_level);
    [self before:m4_meets_t(r, 0) || m4_meets_t(w, 1)];
    [self level:r wrote:0];
    [self level:w wrote:1];
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc copyFromTexture:from sourceSlice:slice sourceLevel:level sourceOrigin:origin sourceSize:size
                                                   toTexture:to destinationSlice:to_slice destinationLevel:to_level destinationOrigin:to_origin];
}
// (All of a texture of one level and one slice, as the frame generator's copies are.)
- (void)copyFromTexture:(id<MTLTexture>)from toTexture:(id<MTLTexture>)to
{
    if (from.mipmapLevelCount != 1 || from.arrayLength != 1 || from.depth != 1) { m4_unknown("a copy of a whole texture of more than one level or slice"); return; }
    [self copyFromTexture:from sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(from.width, from.height, 1)
                toTexture:to destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
}
@end

// `submit`'s render encoder.
API_AVAILABLE(macos(26.0))
@interface VictoryM4Render : NSObject
@end
@implementation VictoryM4Render
#define M4_R ((id<MTL4RenderCommandEncoder>)m4_r.enc)
M4_NOT_KNOWN(MTLRenderCommandEncoder, "MTLRenderCommandEncoder")
API_AVAILABLE(macos(26.0))
static id<MTL4ArgumentTable> m4_table(int stage)
{
    static const MTLRenderStages of[4] = { MTLRenderStageVertex, MTLRenderStageFragment, MTLRenderStageMesh, MTLRenderStageObject };
    if (!(m4_r.tables >> stage & 1)) {
        m4_r.tables |= 1u << stage;
        [M4_R setArgumentTable:(id<MTL4ArgumentTable>)m4_at_r[stage] atStages:of[stage]];
    }
    return (id<MTL4ArgumentTable>)m4_at_r[stage];
}
static int m4_no_place(void) { m4_unknown("a draw buffer's place past the table"); return 0; }
static inline __attribute__((always_inline)) int m4_place(int stage, NSUInteger i)
{
    return __builtin_expect(i < (stage == M4_VERTEX ? M4_BUFS_R : M4_WAR_SLOT), 1) || m4_no_place();
}
API_AVAILABLE(macos(26.0))
static void m4_bind(int stage, __unsafe_unretained id<MTLBuffer> b, NSUInteger offset, NSUInteger i)
{
    if (!m4_place(stage, i)) return;
    m4_check(b);
    m4_base_r[stage][i] = m4_know(b).at;
    [m4_table(stage) setAddress:b ? m4_base_r[stage][i] + offset : 0 atIndex:i];
}
API_AVAILABLE(macos(26.0))
static void m4_bind_offset(int stage, NSUInteger offset, NSUInteger i)
{
    if (m4_place(stage, i)) [m4_table(stage) setAddress:m4_base_r[stage][i] + offset atIndex:i];
}
API_AVAILABLE(macos(26.0))
static void m4_bind_bytes(int stage, const void *bytes, NSUInteger len, NSUInteger i)
{
    if (!m4_place(stage, i)) return;
    m4_base_r[stage][i] = m4_bytes(bytes, len);
    [m4_table(stage) setAddress:m4_base_r[stage][i] atIndex:i];
}
// The calls `submit` makes for thousands of draws a frame, for it to make without a message (`M4_OR`), into the open pass.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
static void m4_vertex_offset(NSUInteger o, NSUInteger i) { m4_bind_offset(M4_VERTEX, o, i); }
static void m4_fragment_offset(NSUInteger o, NSUInteger i) { m4_bind_offset(M4_FRAGMENT, o, i); }
static void m4_draw(MTLPrimitiveType t, NSUInteger s, NSUInteger n, NSUInteger k, NSUInteger b)
{
    [M4_R drawPrimitives:t vertexStart:s vertexCount:n instanceCount:k baseInstance:b];
}
static void m4_draw_at(MTLPrimitiveType t, __unsafe_unretained id<MTLBuffer> b, NSUInteger o)
{
    m4_check(b);
    [M4_R drawPrimitives:t indirectBuffer:m4_know(b).at + o];
}
static void m4_draw_indexed(MTLPrimitiveType t, NSUInteger n, MTLIndexType it, __unsafe_unretained id<MTLBuffer> ib, NSUInteger io, NSUInteger k, NSInteger bv, NSUInteger bi)
{
    m4_check(ib);
    const struct m4_known k_ = m4_know(ib);
    if (io >= k_.length) return; // (no index there)
    [M4_R drawIndexedPrimitives:t indexCount:n indexType:it indexBuffer:k_.at + io indexBufferLength:k_.length - io instanceCount:k baseVertex:bv baseInstance:bi];
}
static void m4_draw_indexed_at(MTLPrimitiveType t, MTLIndexType it, __unsafe_unretained id<MTLBuffer> ib, NSUInteger io, __unsafe_unretained id<MTLBuffer> b, NSUInteger o)
{
    m4_check(ib);
    m4_check(b);
    const struct m4_known k_ = m4_know(ib);
    if (io >= k_.length) return;
    [M4_R drawIndexedPrimitives:t indexType:it indexBuffer:k_.at + io indexBufferLength:k_.length - io indirectBuffer:m4_know(b).at + o];
}
#pragma clang diagnostic pop
- (void)setVertexBuffer:(__unsafe_unretained id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind(M4_VERTEX, b, o, i); }
- (void)setFragmentBuffer:(__unsafe_unretained id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind(M4_FRAGMENT, b, o, i); }
- (void)setFragmentTexture:(__unsafe_unretained id<MTLTexture>)t atIndex:(NSUInteger)i
{
    if (i >= M4_TEXS_R) { m4_unknown("a fragment texture's place past the table"); return; }
    m4_check(t);
    if (m4_apart) m4_show_read(t);
    [m4_table(M4_FRAGMENT) setTexture:t ? t.gpuResourceID : (MTLResourceID){0} atIndex:i];
}
- (void)setMeshBuffer:(__unsafe_unretained id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind(M4_MESH, b, o, i); }
- (void)setObjectBuffer:(__unsafe_unretained id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind(M4_OBJECT, b, o, i); }
- (void)setVertexBufferOffset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind_offset(M4_VERTEX, o, i); }
- (void)setFragmentBufferOffset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind_offset(M4_FRAGMENT, o, i); }
- (void)setMeshBufferOffset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind_offset(M4_MESH, o, i); }
- (void)setObjectBufferOffset:(NSUInteger)o atIndex:(NSUInteger)i { m4_bind_offset(M4_OBJECT, o, i); }
- (void)setVertexBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { m4_bind_bytes(M4_VERTEX, p, n, i); }
- (void)setFragmentBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { m4_bind_bytes(M4_FRAGMENT, p, n, i); }
- (void)setMeshBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { m4_bind_bytes(M4_MESH, p, n, i); }
- (void)setObjectBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { m4_bind_bytes(M4_OBJECT, p, n, i); }
- (void)setVertexBuffer:(__unsafe_unretained id<MTLBuffer>)b offset:(NSUInteger)o attributeStride:(NSUInteger)stride atIndex:(NSUInteger)i
{
    if (!m4_place(M4_VERTEX, i)) return;
    m4_check(b);
    m4_base_r[M4_VERTEX][i] = b.gpuAddress;
    [m4_table(M4_VERTEX) setAddress:b ? b.gpuAddress + o : 0 attributeStride:stride atIndex:i];
}
// (Without OVERLAP the pass waited with all its stages when it began, and its end updates.)
- (void)waitForFence:(id<MTLFence>)f beforeStages:(MTLRenderStages)stages
{
    if (!m4_overlap() || m4_apart) return;
    const unsigned bit = m4_fence_bit(f);
    for (int i = 0; i < M4_FENCES; i++) if (bit >> i & 1) [M4_R waitForFence:m4_fence[i] beforeEncoderStages:(MTLStages)stages];
    if (bit & 1) m4_alias_barrier(M4_R, (MTLStages)stages, 0);
}
- (void)updateFence:(id<MTLFence>)f afterStages:(MTLRenderStages)stages
{
    if (!m4_overlap() || m4_apart) return;
    const unsigned bit = m4_fence_bit(f);
    for (int i = 0; i < M4_FENCES; i++) if (bit >> i & 1) [M4_R updateFence:m4_fence[i] afterEncoderStages:(MTLStages)stages];
}
- (void)endEncoding
{
    if (!m4_overlap() && !m4_apart) [M4_R updateFence:m4_fence[0] afterEncoderStages:(MTLStages)M4_RENDER_STAGES];
    [M4_R endEncoding];
    if (!m4_apart) m4_owe |= M4_OWE_DRAWS;
    m4_r.enc = nil;
    m4_r.held = nil;
}
- (void)setLabel:(NSString *)label { M4_R.label = label; }
- (void)insertDebugSignpost:(NSString *)s { [M4_R insertDebugSignpost:s]; }
- (void)useResource:(__unsafe_unretained id<MTLResource>)r usage:(MTLResourceUsage)u stages:(MTLRenderStages)s { (void)u; (void)s; m4_check(r); }
// (No barrier within a pass waits for its fragment stage: Apple's GPUs have none, as `barrier_after` says.)
- (void)barrierAfter:(MTLRenderStages)after before:(MTLRenderStages)before
{
    const MTLStages from = (MTLStages)(after & ~(MTLRenderStageFragment | MTLRenderStageTile));
    if (!from) return;
    [M4_R barrierAfterEncoderStages:from beforeEncoderStages:(MTLStages)before visibilityOptions:m4_overlap() ? MTL4VisibilityOptionDevice : M4_FLUSH_ALL];
    atomic_fetch_add_explicit(&m4_n_pass, 1, memory_order_relaxed);
}
- (void)memoryBarrierWithScope:(MTLBarrierScope)scope afterStages:(MTLRenderStages)after beforeStages:(MTLRenderStages)before { (void)scope; [self barrierAfter:after before:before]; }
- (void)memoryBarrierWithResources:(const id<MTLResource> *)r count:(NSUInteger)n afterStages:(MTLRenderStages)after beforeStages:(MTLRenderStages)before
{
    (void)r; (void)n;
    [self barrierAfter:after before:before];
}
- (void)setRenderPipelineState:(__unsafe_unretained id<MTLRenderPipelineState>)p { if (pw_on()) pw_used((u64)(uintptr_t)(__bridge void *)p); [M4_R setRenderPipelineState:p]; }
- (void)setDepthStencilState:(__unsafe_unretained id<MTLDepthStencilState>)s { [M4_R setDepthStencilState:s]; }
- (void)setCullMode:(MTLCullMode)m { [M4_R setCullMode:m]; }
- (void)setFrontFacingWinding:(MTLWinding)w { [M4_R setFrontFacingWinding:w]; }
- (void)setTriangleFillMode:(MTLTriangleFillMode)m { [M4_R setTriangleFillMode:m]; }
- (void)setDepthBias:(float)b slopeScale:(float)s clamp:(float)c { [M4_R setDepthBias:b slopeScale:s clamp:c]; }
- (void)setDepthClipMode:(MTLDepthClipMode)m { [M4_R setDepthClipMode:m]; }
- (void)setViewports:(const MTLViewport *)v count:(NSUInteger)n { [M4_R setViewports:v count:n]; }
- (void)setScissorRects:(const MTLScissorRect *)r count:(NSUInteger)n { [M4_R setScissorRects:r count:n]; }
- (void)setViewport:(MTLViewport)v { [M4_R setViewport:v]; }
- (void)setScissorRect:(MTLScissorRect)r { [M4_R setScissorRect:r]; }
- (void)setBlendColorRed:(float)r green:(float)g blue:(float)b alpha:(float)a { [M4_R setBlendColorRed:r green:g blue:b alpha:a]; }
- (void)setStencilFrontReferenceValue:(uint32_t)f backReferenceValue:(uint32_t)b { [M4_R setStencilFrontReferenceValue:f backReferenceValue:b]; }
- (void)setVisibilityResultMode:(MTLVisibilityResultMode)m offset:(NSUInteger)o { [M4_R setVisibilityResultMode:m offset:o]; }
- (void)drawPrimitives:(MTLPrimitiveType)t vertexStart:(NSUInteger)s vertexCount:(NSUInteger)n { [M4_R drawPrimitives:t vertexStart:s vertexCount:n]; }
- (void)drawPrimitives:(MTLPrimitiveType)t vertexStart:(NSUInteger)s vertexCount:(NSUInteger)n instanceCount:(NSUInteger)k baseInstance:(NSUInteger)b { m4_draw(t, s, n, k, b); }
- (void)drawPrimitives:(MTLPrimitiveType)t indirectBuffer:(__unsafe_unretained id<MTLBuffer>)b indirectBufferOffset:(NSUInteger)o { m4_draw_at(t, b, o); }
- (void)drawIndexedPrimitives:(MTLPrimitiveType)t indexCount:(NSUInteger)n indexType:(MTLIndexType)it indexBuffer:(__unsafe_unretained id<MTLBuffer>)ib indexBufferOffset:(NSUInteger)io
                instanceCount:(NSUInteger)k baseVertex:(NSInteger)bv baseInstance:(NSUInteger)bi { m4_draw_indexed(t, n, it, ib, io, k, bv, bi); }
- (void)drawIndexedPrimitives:(MTLPrimitiveType)t indexType:(MTLIndexType)it indexBuffer:(__unsafe_unretained id<MTLBuffer>)ib indexBufferOffset:(NSUInteger)io
               indirectBuffer:(__unsafe_unretained id<MTLBuffer>)b indirectBufferOffset:(NSUInteger)o { m4_draw_indexed_at(t, it, ib, io, b, o); }
- (void)drawMeshThreadgroups:(MTLSize)groups threadsPerObjectThreadgroup:(MTLSize)object threadsPerMeshThreadgroup:(MTLSize)mesh
{
    [M4_R drawMeshThreadgroups:groups threadsPerObjectThreadgroup:object threadsPerMeshThreadgroup:mesh];
}
// (WinMac: macOS 26 draws a second indirect mesh draw in a row with the first one's arguments, unless something bound
// changed between them: a place no program reads.)
- (void)drawMeshThreadgroupsWithIndirectBuffer:(__unsafe_unretained id<MTLBuffer>)b indirectBufferOffset:(NSUInteger)o threadsPerObjectThreadgroup:(MTLSize)object
                     threadsPerMeshThreadgroup:(MTLSize)mesh
{
    m4_check(b);
    const u64 turn = m4_war.gpuAddress + (m4_war_turn++ & 1 ? 16 : 0);
    [m4_table(M4_MESH) setAddress:turn atIndex:M4_WAR_SLOT];
    [m4_table(M4_OBJECT) setAddress:turn atIndex:M4_WAR_SLOT];
    [M4_R drawMeshThreadgroupsWithIndirectBuffer:m4_know(b).at + o threadsPerObjectThreadgroup:object threadsPerMeshThreadgroup:mesh];
}
@end

// What `submit`'s completed handler is given: the times and the error of all parts of the submission.
@interface VictoryM4Done : NSObject
@property (nonatomic) MTLCommandBufferStatus status;
@property (nonatomic, strong) NSError *error;
@property (nonatomic) CFTimeInterval GPUStartTime, GPUEndTime, kernelStartTime, kernelEndTime;
@property (nonatomic) double busy; // s: the parts' own time, without what lies between them
@property (nonatomic, strong) id commandQueue;
@property (nonatomic, copy) NSString *label;
@end
@implementation VictoryM4Done
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s { return m4_signature(@protocol(MTLCommandBuffer), s) ?: [super methodSignatureForSelector:s]; }
- (void)forwardInvocation:(NSInvocation *)i // (on m4_fed: nothing is encoded there, so it is only said)
{
    fprintf(stderr, "victory_metal: Metal 4: NOT KNOWN HERE: -[MTLCommandBuffer %s] of one that is done; it answers zero\n", sel_getName(i.selector));
    void *none = calloc(1, i.methodSignature.methodReturnLength + 1);
    if (i.methodSignature.methodReturnLength) [i setReturnValue:none];
    free(none);
}
@end
// A submission in flight (after its commit, or that of its first part, on m4_fed alone).
@interface VictoryM4Sent : NSObject {
@public
    int left; // the parts that have not ended, and one more while the last is not sent (VICTORY_METAL4_EARLY)
    u64 serial;
    double start, end;
    struct { double start, end; } part[M4_PARTS];
    int parts;
    int apart; // a present's, on its own queue: its end waits for no other's to be told
    NSError *error;
    NSMutableArray *handlers;
}
@end
@implementation VictoryM4Sent
@end

static void m4_over(VictoryM4Sent *s)
{
    @autoreleasepool {
        // (All its parts have ended. One that failed may have signalled nothing, nor may a queue that was left, and the title
        // waits for its serial.)
        if ((s->error || !atomic_load(&m4_on)) && event.signaledValue < s->serial) event.signaledValue = s->serial;
        VictoryM4Done *d = [VictoryM4Done new];
        d.status = s->error ? MTLCommandBufferStatusError : MTLCommandBufferStatusCompleted;
        d.error = s->error;
        d.GPUStartTime = s->start;
        d.GPUEndTime = s->end;
        // (In the order of their starts, what overlaps once.)
        double busy = 0, to = 0;
        for (unsigned left = (1u << s->parts) - 1; left;) {
            int first = -1;
            for (int i = 0; i < s->parts; i++) if ((left >> i & 1) && (first < 0 || s->part[i].start < s->part[first].start)) first = i;
            left &= ~(1u << first);
            busy += fmax(0.0, s->part[first].end - fmax(s->part[first].start, to));
            to = fmax(to, s->part[first].end);
        }
        d.busy = busy;
        for (MTLCommandBufferHandler h in s->handlers) h((id<MTLCommandBuffer>)(id)d);
        m4_say();
    }
}
static void m4_told(void); // the handlers of the submissions that are over, up to the first that is not (on m4_fed)
// A part of `s` has ended (on m4_fed). The handlers run in the order of the submissions, as Metal 3's do: Metal 4 may tell
// of a later one first.
static void m4_part_over(VictoryM4Sent *s, double start, double end, NSError *error)
{
    if (end > start && start > 0) {
        if (s->start <= 0 || start < s->start) s->start = start;
        if (end > s->end) s->end = end;
        if (s->parts < M4_PARTS) { s->part[s->parts].start = start; s->part[s->parts++].end = end; }
    }
    if (error && !s->error) s->error = error;
    s->left--;
    if (s->apart) { if (s->left <= 0) m4_over(s); return; }
    m4_told();
}
static void m4_told(void)
{
    while (m4_fifo.count && ((VictoryM4Sent *)m4_fifo[0])->left <= 0) {
        VictoryM4Sent *first = m4_fifo[0];
        [m4_fifo removeObjectAtIndex:0];
        m4_over(first);
    }
}

static double gpu_seconds(id<MTLCommandBuffer> done)
{
    return [(id)done isKindOfClass:[VictoryM4Done class]] ? ((VictoryM4Done *)(id)done).busy : done.GPUEndTime - done.GPUStartTime;
}

// What was put into the residency set since its last commit counts from this command buffer on. (`submit` does it for its own, and promote_texture calls this.)
static void m4_settle(void)
{
    os_unfair_lock_lock(&residency_lock);
    if (residency_dirty) {
        [residency commit];
        if (res_batch()) { keep_resident(); residency_unrequested = 0; }
        residency_dirty = 0;
    }
    os_unfair_lock_unlock(&residency_lock);
}

// VICTORY_METAL_WAKE=1 (off by default; Metal 4 alone): the GPU is woken for what a call is about to encode. After a pause of 3 to 5 ms it
// begins what it is given some 0.5 ms late, 0.02 ms late where it was given a kernel of one thread 0.25 ms before, 0.08 where 0.5 before
// (the wake test of 006947da, M1 Max, 30 December); after one of 1 ms there is nothing to win. So a submission of the title's that begins
// with nothing under way on Metal 4's queues, WK_PAUSE after the last of it ended, sends one such kernel before anything else, and no other:
// the entry `wake_soon`, called before the heaps are synced. (At the start of `submit`, where 47b0692e sent it, four in five came less than
// 0.25 ms before the call's own work: 0.48 ms late became 0.38 in the drive, two runs of 30 December.) The kernel writes a word of its own,
// in a command buffer of its own: no fence, no serial, nothing the title's work is ordered by. (Work on the Metal 3 queue is not looked at:
// at most a kernel too many.) With VICTORY_METAL_AB=wake it is sent in every other AB_FRAMES presents; both halves count their pauses, the
// time from that place to the call's own work and how late the GPU began it, so they can be told apart by that alone. The world's frames are
// counted apart from the loading's and the menu's: those of WK_WORLD calls or more (1 to 4 there, 12 to 19 in the drive).
#define WK_PAUSE 0.0015
#define WK_CLOSE 0.00025
#define WK_FAR 0.001
enum { WK_RING = 4, WK_WORLD = 8, WK_LEADS = 3 };
static struct {
    __strong id alloc[WK_RING], cb[WK_RING], table, pipe;
    __strong dispatch_semaphore_t free[WK_RING];
    __strong id<MTLBuffer> word;
    unsigned next;
} wk;                      // made once, then under submit_lock
static _Atomic int wk_made; // it is there and is used
static os_unfair_lock wk_lock = OS_UNFAIR_LOCK_INIT;
static int wk_out;         // under wk_lock, as the rest: command buffers under way, the small ones not counted
static double wk_over;     // when the last of them ended (s)
static struct wk_count {
    u64 frames, calls, busy, missed; // calls: `submit`'s; those with work under way; those after a pause that `wake_soon` did not see
    u64 paused, sent, unused;        // submissions that began after a pause; small ones sent; pauses with no work of the title's before the next submission
    double pause, gpu;               // s, summed: the pauses; the small ones' own GPU time
    struct { u64 n; double ahead, late, most; } by[WK_LEADS]; // by the time from the submission's beginning to its own work: how many the GPU began; that time and how late it began, summed (s); the latest
} wk_n[2][2];              // by half of VICTORY_METAL_AB=wake (all in the second without it), and by `wk_world`
static int wk_world;       // whether the frame before had WK_WORLD calls or more
static unsigned wk_calls;  // the calls of this one
static struct wk_note { int half, world; double at, sent; } wk_due = { -1, 0, 0, 0 }; // (under submit_lock) the submission after a pause whose own work is not sent yet; when it began, and when that was sent
static int wk_asked(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL_WAKE", 0);
    return on;
}
static id m4_new_table(NSUInteger buffers, NSUInteger textures, BOOL strides) API_AVAILABLE(macos(26.0));
API_AVAILABLE(macos(26.0))
static void wk_make(void)
{
    if (!wk_asked()) return;
    NSError *e = nil;
    id<MTLLibrary> lib = [device newLibraryWithSource:@"#include <metal_stdlib>\nusing namespace metal;\nkernel void wk_small(device uint *o [[buffer(0)]]) { o[0] = 1; }\n" options:nil error:&e];
    wk.pipe = lib ? [device newComputePipelineStateWithFunction:[lib newFunctionWithName:@"wk_small"] error:&e] : nil;
    wk.table = m4_new_table(1, 0, NO);
    wk.word = lg_buffer(LG_HELPERS, 16, MTLResourceStorageModePrivate | MTLResourceHazardTrackingModeUntracked);
    int made = wk.pipe && wk.table && wk.word;
    for (int i = 0; i < WK_RING; i++) {
        wk.alloc[i] = [device newCommandAllocator];
        wk.cb[i] = [device newCommandBuffer];
        wk.free[i] = dispatch_semaphore_create(1);
        made = made && wk.alloc[i] && wk.cb[i] && wk.free[i];
    }
    if (made) [(id<MTL4ArgumentTable>)wk.table setAddress:wk.word.gpuAddress atIndex:0];
    atomic_store(&wk_made, made);
    if (made) fprintf(stderr, "victory_metal: VICTORY_METAL_WAKE=1: a submission of the title's that finds the GPU with nothing to do for %.1f ms sends a kernel of one thread before its heaps are synced%s\n",
                      WK_PAUSE * 1e3, ab_name() && !strcmp(ab_name(), "wake") ? ", in half B of VICTORY_METAL_AB=wake" : "");
    else fprintf(stderr, "victory_metal: VICTORY_METAL_WAKE=1 does nothing: %s\n", e.localizedDescription.UTF8String ?: "its command buffers could not be made");
}
// At the start of `submit`, under submit_lock: counts the call, and a pause that `wake_soon` was not there for.
static void wk_begin(void)
{
    if (!atomic_load_explicit(&wk_made, memory_order_relaxed)) return;
    const int half = ab_for("wake") != 0;
    const double now = tl_now();
    os_unfair_lock_lock(&wk_lock);
    struct wk_count *const n = &wk_n[half][wk_world];
    n->calls++;
    n->busy += wk_out > 0;
    n->missed += wk_due.half < 0 && !wk_out && wk_over > 0 && now - wk_over >= WK_PAUSE;
    wk_calls++;
    os_unfair_lock_unlock(&wk_lock);
}
// Where a submission of the title's begins, before its heaps are synced (`wake_soon`), under submit_lock.
static void wk_soon(void)
{
    if (!atomic_load_explicit(&wk_made, memory_order_relaxed)) return;
    if (!atomic_load(&m4_on) || atomic_load(&m4_fault)) { wk_due.half = -1; return; }
    if (@available(macOS 26.0, *)) {
        const int half = ab_for("wake") != 0;
        const double now = tl_now();
        // (The submission before is handed over and not encoded yet: this is the pause it saw, and its small one is on its way.)
        if (wk_due.half >= 0 && now - wk_due.at < WK_PAUSE) return;
        os_unfair_lock_lock(&wk_lock);
        struct wk_count *const n = &wk_n[half][wk_world];
        const int world = wk_world, due = !wk_out && wk_over > 0 && now - wk_over >= WK_PAUSE;
        if (wk_due.half >= 0) wk_n[wk_due.half][wk_due.world].unused++;
        if (due) { n->paused++; n->pause += now - wk_over; }
        os_unfair_lock_unlock(&wk_lock);
        wk_due = (struct wk_note){ due ? half : -1, world, now, 0 };
        if (!due || !half) return;
        const int slot = wk.next % WK_RING;
        dispatch_semaphore_t slot_free = wk.free[slot];
        if (dispatch_semaphore_wait(slot_free, DISPATCH_TIME_NOW)) return; // (four of them not told of yet)
        wk.next++;
        id<MTL4CommandBuffer> cb = wk.cb[slot];
        [(id<MTL4CommandAllocator>)wk.alloc[slot] reset];
        [cb beginCommandBufferWithAllocator:(id<MTL4CommandAllocator>)wk.alloc[slot]];
        id<MTL4ComputeCommandEncoder> c = [cb computeCommandEncoder];
        if (!c) { [cb endCommandBuffer]; dispatch_semaphore_signal(slot_free); return; }
        [c setComputePipelineState:(id<MTLComputePipelineState>)wk.pipe];
        [c setArgumentTable:(id<MTL4ArgumentTable>)wk.table];
        [c dispatchThreadgroups:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
        [c endEncoding];
        [cb endCommandBuffer];
        MTL4CommitOptions *o = [MTL4CommitOptions new];
        on_fed(o, ^(id<MTL4CommitFeedback> f) {
            const double start = f.GPUStartTime, end = f.GPUEndTime;
            NSError *error = f.error;
            dispatch_semaphore_signal(slot_free);
            if (end > start) {
                os_unfair_lock_lock(&wk_lock);
                n->gpu += end - start;
                os_unfair_lock_unlock(&wk_lock);
            }
            // (A fault of the title's own is told by its own command buffer.)
            if (error && atomic_exchange(&wk_made, 0))
                fprintf(stderr, "victory_metal: VICTORY_METAL_WAKE: no more small ones: one failed: %s code %ld, IOGPU %ld (%s)\n", error.domain.UTF8String ?: "?", (long)error.code,
                        m4_iogpu_code(error, 0), error.localizedDescription.UTF8String ?: "?");
        });
        const id<MTL4CommandBuffer> one[1] = { cb };
        [(id<MTL4CommandQueue>)m4_q commit:one count:1 options:o];
        os_unfair_lock_lock(&wk_lock);
        n->sent++;
        os_unfair_lock_unlock(&wk_lock);
    }
}
// A command buffer about to be committed to one of Metal 4's queues; `title`: the title's own (under submit_lock then).
static struct wk_note wk_sending(int title)
{
    struct wk_note of = { -1, 0, 0, 0 };
    if (!wk_asked()) return of;
    const double now = tl_now();
    if (title) { of = wk_due; wk_due.half = -1; of.sent = now; }
    os_unfair_lock_lock(&wk_lock);
    wk_out++;
    os_unfair_lock_unlock(&wk_lock);
    return of;
}
// And its end.
static void wk_ended(struct wk_note of, double start, double end)
{
    if (!wk_asked()) return;
    os_unfair_lock_lock(&wk_lock);
    wk_out--;
    if (end > wk_over) wk_over = end;
    if (of.half >= 0 && end > start) {
        const double late = fmax(0.0, start - of.sent), ahead = of.sent - of.at;
        __auto_type n = &wk_n[of.half][of.world].by[ahead < WK_CLOSE ? 0 : ahead < WK_FAR ? 1 : 2];
        n->n++;
        n->ahead += ahead;
        n->late += late;
        if (late > n->most) n->most = late;
    }
    os_unfair_lock_unlock(&wk_lock);
}
static void wk_frame(void)
{
    if (!atomic_load_explicit(&wk_made, memory_order_relaxed)) return;
    os_unfair_lock_lock(&wk_lock);
    wk_n[ab_for("wake") != 0][wk_world].frames++;
    wk_world = wk_calls >= WK_WORLD;
    wk_calls = 0;
    os_unfair_lock_unlock(&wk_lock);
}
// All since the start, so that two lines of a run give what lies between them.
static void wk_say(void)
{
    if (!wk_asked()) return;
    struct wk_count all[2][2];
    os_unfair_lock_lock(&wk_lock);
    memcpy(all, wk_n, sizeof all);
    os_unfair_lock_unlock(&wk_lock);
    for (int k = 0; k < 4; k++) {
        const struct wk_count *const n = &all[k >> 1][k & 1];
        if (!n->frames && !n->calls) continue;
        u64 begun = 0;
        double ahead = 0, late = 0;
        for (int i = 0; i < WK_LEADS; i++) { begun += n->by[i].n; ahead += n->by[i].ahead; late += n->by[i].late; }
        char by[400];
        int at = 0;
        for (int i = 0; i < WK_LEADS; i++)
            at += snprintf(by + at, sizeof by - (size_t)at, "%s%s %llu: %.0f us (%.0f at most)", i ? "; " : "", i == 0 ? "under 250 us" : i == 1 ? "250 us to 1 ms" : "longer",
                           n->by[i].n, n->by[i].n ? n->by[i].late * 1e6 / (double)n->by[i].n : 0.0, n->by[i].most * 1e6);
        fprintf(stderr, "victory_metal: wake (VICTORY_METAL_WAKE, since the start), %s, %s: %llu frames, %llu calls, %llu of them with work under way; submissions begun after a pause of %.1f ms or longer "
                "%llu (%.2f a frame, %.2f ms on average), %llu with no work of their own, %llu more pauses met by a call alone; small ones sent %llu, %.1f us of GPU time each; the call's own work came %.0f us "
                "after the submission began, and the GPU began it %.0f us after it was sent, on average over %llu; by the first of the two: %s\n", k >> 1 ? "on" : "off (half A)",
                k & 1 ? "the world (frames after one of 8 calls or more)" : "loading and menus", n->frames, n->calls, n->busy, WK_PAUSE * 1e3, n->paused,
                n->frames ? (double)n->paused / (double)n->frames : 0.0, n->paused ? n->pause * 1e3 / (double)n->paused : 0.0, n->unused, n->missed, n->sent,
                n->sent ? n->gpu * 1e6 / (double)n->sent : 0.0, begun ? ahead * 1e6 / (double)begun : 0.0, begun ? late * 1e6 / (double)begun : 0.0, begun, by);
    }
}
static void wk_counts(u64 n[5])
{
    os_unfair_lock_lock(&wk_lock);
    memset(n, 0, 5 * sizeof n[0]);
    for (int k = 0; k < 4; k++) {
        const struct wk_count *const c = &wk_n[k >> 1][k & 1];
        n[0] += c->sent;
        n[1] += c->paused;
        for (int i = 0; i < WK_LEADS; i++) n[2] += c->by[i].n;
        n[3] += c->calls;
    }
    n[4] = (u64)atomic_load(&wk_made);
    os_unfair_lock_unlock(&wk_lock);
}

// `submit`'s command buffer: one or more of Metal 4's, with one of Metal 3 between them for each upscaling. Nothing is sent
// before `commit`, so one that cannot be is only dropped. With VICTORY_METAL4_EARLY parts may be sent before it (`early`): then what
// is dropped is the part not sent, and `commit` still follows, for the serial (`m4_cut_off`).
API_AVAILABLE(macos(26.0))
@interface VictoryM4Commands : NSObject {
@public
    struct { int slot; __strong id<MTLCommandBuffer> side; u64 in, out; } part[M4_PARTS];
    int parts;
    NSMutableArray *handlers;
    __strong id<MTLSharedEvent> told;
    u64 value;
    int own; // 0: the title's; else what of ours it is, by kind (M4_FELL_...)
    __strong id<MTLDrawable> shown;
    double hold; // s: the least time the drawable stays, or 0
    __strong VictoryM4Sent *begun; // what `early` has sent parts of
    int cuts;
    u64 since;      // ns: when the open part was begun (VICTORY_METAL4_EARLY)
    u64 since_word; // and at which word of the title's stream
    unsigned since_encoders;
    int noted;      // `m4_n_early_of` has it
}
@end
@implementation VictoryM4Commands
M4_NOT_KNOWN(MTLCommandBuffer, "MTLCommandBuffer")
- (int)open
{
    if (parts == M4_PARTS) { m4_unknown("a command buffer in more parts than there is room for"); return 0; }
    // (A place a present still has is passed by: its drawable may be long in coming, and the title's work does not wait for that.)
    int slot = (int)(m4_next % M4_RING), taken = 0;
    for (int i = 0; i < M4_RING && m4_ring[slot].shows && !(taken = dispatch_semaphore_wait(m4_ring[slot].free, DISPATCH_TIME_NOW) == 0); i++) slot = (int)(++m4_next % M4_RING);
    struct m4_slot *s = &m4_ring[slot];
    if (!taken && dispatch_semaphore_wait(s->free, DISPATCH_TIME_NOW)) {
        const u64 t = now_ns();
        int got = 0;
        for (int i = 0; i < m4_wait_secs() && !got && atomic_load(&m4_on); i++)
            got = dispatch_semaphore_wait(s->free, dispatch_time(DISPATCH_TIME_NOW, (int64_t)NSEC_PER_SEC)) == 0;
        atomic_fetch_add(&m4_ring_n, 1);
        atomic_fetch_add(&m4_ring_ns, now_ns() - t);
        if (!got) {
            snprintf(m4_why, sizeof m4_why, "no command buffer of the ring came free");
            m4_leave(0, "no command buffer of its ring came free for as long as VICTORY_METAL4_WAIT_SECS allows");
            m4_bad = 1;
            return 0;
        }
    }
    m4_next++;
    pw_tick();
    memset(m4_known, 0, sizeof m4_known);
    s->shows = 0;
    s->used = 0;
    if (fc_on()) { // (log only: "wired rose", "wired fell")
        const u64 held = [(id<MTL4CommandAllocator>)s->alloc allocatedSize];
        atomic_fetch_add(&m4_alloc_bytes, held - s->held);
        s->held = held;
    }
    [(id<MTL4CommandAllocator>)s->alloc reset];
    [(id<MTL4CommandBuffer>)s->cb beginCommandBufferWithAllocator:(id<MTL4CommandAllocator>)s->alloc];
    part[parts].slot = slot;
    part[parts].side = nil;
    parts++;
    m4_cur = slot;
    m4_cb = s->cb;
    if (m4_early_ns()) { since = now_ns(); since_encoders = m4_at.passes + m4_at.computes; }
    return 1;
}
- (void)close
{
    if (m4_cur < 0) return;
    if (m4_r.enc) { [M4_R endEncoding]; m4_r.enc = nil; m4_r.held = nil; } // (only of one that is dropped)
    m4_compute_ends();
    [(id<MTL4CommandBuffer>)m4_cb endCommandBuffer];
    m4_cur = -1;
    m4_cb = nil;
}
static VictoryM4Compute *m4_compute_object API_AVAILABLE(macos(26.0));
static VictoryM4Blit *m4_blit_object API_AVAILABLE(macos(26.0));
static VictoryM4Render *m4_render_object API_AVAILABLE(macos(26.0));
- (id)computeCommandEncoderWithDispatchType:(MTLDispatchType)type
{
    VictoryM4Compute *e = m4_compute_object;
    e->waits = m4_overlap() ? 0 : 1;
    e->updates = m4_overlap() ? 0 : 1;
    e->begun = 0;
    e->serial = type == MTLDispatchTypeSerial;
    return e;
}
- (id)computeCommandEncoder { return [self computeCommandEncoderWithDispatchType:MTLDispatchTypeSerial]; }
- (id)blitCommandEncoder
{
    VictoryM4Blit *e = m4_blit_object;
    e->waits = m4_overlap() ? 0 : 1;
    e->updates = m4_overlap() ? 0 : 1;
    e->begun = 0;
    return e;
}
- (id)renderCommandEncoderWithDescriptor:(MTLRenderPassDescriptor *)p
{
    m4_compute_ends();
    // (Filled in as Metal 4's own from the start, `m4_pass_new`: there is nothing to carry over.)
    const int own_kind = [p isKindOfClass:[MTL4RenderPassDescriptor class]];
    MTL4RenderPassDescriptor *d = own_kind ? (MTL4RenderPassDescriptor *)(id)p : [MTL4RenderPassDescriptor new];
    for (NSUInteger i = 0; i < 8; i++) {
        MTLRenderPassColorAttachmentDescriptor *a = p.colorAttachments[i];
        if (!a.texture) continue;
        m4_check(a.texture);
        m4_tenant_draws(a.texture);
        if (!own_kind) d.colorAttachments[i] = a;
    }
    if (p.depthAttachment.texture) { m4_check(p.depthAttachment.texture); m4_tenant_draws(p.depthAttachment.texture); if (!own_kind) d.depthAttachment = p.depthAttachment; }
    if (p.stencilAttachment.texture) { m4_check(p.stencilAttachment.texture); m4_tenant_draws(p.stencilAttachment.texture); if (!own_kind) d.stencilAttachment = p.stencilAttachment; }
    if (!own_kind) {
        d.renderTargetArrayLength = p.renderTargetArrayLength;
        d.renderTargetWidth = p.renderTargetWidth;
        d.renderTargetHeight = p.renderTargetHeight;
        d.defaultRasterSampleCount = p.defaultRasterSampleCount;
        d.tileWidth = p.tileWidth;
        d.tileHeight = p.tileHeight;
        d.imageblockSampleLength = p.imageblockSampleLength;
        d.threadgroupMemoryLength = p.threadgroupMemoryLength;
    }
    if (p.visibilityResultBuffer) {
        m4_check(p.visibilityResultBuffer);
        if (!own_kind) {
            d.visibilityResultBuffer = p.visibilityResultBuffer;
            d.visibilityResultType = p.visibilityResultType;
        }
    }
    id<MTL4RenderCommandEncoder> e = [(id<MTL4CommandBuffer>)m4_cb renderCommandEncoderWithDescriptor:d];
    if (!e) { m4_unknown("no render encoder was given"); return nil; }
    atomic_fetch_add_explicit(&m4_n_render, 1, memory_order_relaxed);
    m4_r.held = e;
    m4_r.enc = e;
    m4_at.passes++;
    __unsafe_unretained id<MTLTexture> colour = p.colorAttachments[0].texture, depth = p.depthAttachment.texture, any = colour ?: depth;
    m4_at.w = (unsigned)any.width;
    m4_at.h = (unsigned)any.height;
    m4_at.colour = colour.pixelFormat;
    m4_at.depth = depth.pixelFormat;
    m4_r.tables = 0;
    if (m4_apart) return m4_render_object; // (its queue waits for the title's before it begins)
    if (!m4_overlap()) [e waitForFence:m4_fence[0] beforeEncoderStages:(MTLStages)M4_RENDER_STAGES];
    if (m4_whole_due()) [e barrierAfterQueueStages:MTLStageAll beforeStages:(MTLStages)M4_RENDER_STAGES visibilityOptions:M4_FLUSH_ALL];
    return m4_render_object;
}
// A command buffer of the Metal 3 queue in the middle of this one (MetalFX), and on after it.
- (id<MTLCommandBuffer>)sideBegins
{
    if (parts + 2 > M4_PARTS) { m4_unknown("more upscalings in a command buffer than there is room for"); return nil; }
    id<MTLCommandBuffer> side = [queue commandBuffer];
    if (!side) { m4_unknown("no Metal 3 command buffer for MetalFX"); return nil; }
    [self close];
    part[parts].slot = -1;
    part[parts].side = side;
    part[parts].in = atomic_fetch_add(&m4_xval, 1) + 1;
    [side encodeWaitForEvent:m4_xev value:part[parts].in];
    parts++;
    return side;
}
- (int)sideEnds
{
    part[parts - 1].out = atomic_fetch_add(&m4_xval, 1) + 1;
    [part[parts - 1].side encodeSignalEvent:m4_xev value:part[parts - 1].out];
    m4_whole = 1;
    return [self open];
}
- (void)addCompletedHandler:(MTLCommandBufferHandler)h
{
    if (!handlers) handlers = [NSMutableArray new];
    [handlers addObject:[h copy]];
}
- (void)encodeSignalEvent:(id<MTLSharedEvent>)e value:(uint64_t)v { told = e; value = v; }
- (void)presentDrawable:(id<MTLDrawable>)d { shown = d; hold = 0; }
- (void)presentDrawable:(id<MTLDrawable>)d afterMinimumDuration:(CFTimeInterval)s { shown = d; hold = s; }
// Part `i`, a command buffer of Metal 4's that is closed, to queue `q`.
- (void)send:(int)i to:(id<MTL4CommandQueue>)q of:(VictoryM4Sent *)sent serial:(u64)serial show:(u64)show
{
    const int apart = sent->apart;
    m4_ring[part[i].slot].shows = apart;
    const u64 seq = fc_sent(own ? FC_INSIDE : FC_TITLE);
    const struct wk_note woken = wk_sending(!own); // (VICTORY_METAL_WAKE)
    const char *const who = own == M4_FELL_PRESENT ? "a present" : own ? "a command buffer of the frame generator's" : "a command buffer of the title's";
    dispatch_semaphore_t slot_free = m4_ring[part[i].slot].free;
    MTL4CommitOptions *o = [MTL4CommitOptions new];
    on_fed(o, ^(id<MTL4CommitFeedback> f) {
        const double start = f.GPUStartTime, end = f.GPUEndTime;
        NSError *error = f.error;
        if (!apart) atomic_fetch_sub(&m4_flying, 1);
        wk_ended(woken, start, end);
        fc_done(seq, start, end);
        dispatch_semaphore_signal(slot_free);
        if (error && show && m4_show_over.signaledValue < show) m4_show_over.signaledValue = show;
        on_queue(m4_fed, ^{
            if (error) m4_note_fault(error, serial, who, apart);
            m4_part_over(sent, start, end, error);
        });
    });
    const id<MTL4CommandBuffer> one[1] = { (id<MTL4CommandBuffer>)m4_ring[part[i].slot].cb };
    if (!apart) atomic_fetch_add(&m4_flying, 1);
    [q commit:one count:1 options:o];
    atomic_fetch_add_explicit(&m4_n_buffers, 1, memory_order_relaxed);
}
// VICTORY_METAL4_EARLY: what is encoded goes to the GPU, and the rest into another command buffer. Between two encoders of `submit`, with
// the residency set committed; 0: there is no other, and nothing more can be encoded. The order needs nothing here: fences and the
// queue's barriers hold across command buffers of one queue, and what the next encoder owes (`m4_owe`) stays owed. The serial is
// signalled behind the last part (`commit`), so nothing the title or `retire` waits for comes sooner than without the cut.
- (int)early
{
    [self close];
    id<MTL4CommandQueue> q = m4_q;
    VictoryM4Sent *sent = begun;
    if (!sent) {
        begun = sent = [VictoryM4Sent new];
        sent->left = 1; // (the rest, until `commit`)
        on_queue(m4_fed, ^{ [m4_fifo addObject:sent]; });
        m4_after_shows(0);
        if (m4_due) { [q waitForEvent:m4_xev value:m4_due]; m4_due = 0; }
    }
    on_queue(m4_fed, ^{ sent->left++; });
    [self send:0 to:q of:sent serial:__atomic_load_n(&last_serial, __ATOMIC_ACQUIRE) + 1 show:0];
    m4_dirty = 1;
    parts = 0;
    cuts++;
    return [self open];
}
- (void)commit
{
    [self close];
    id<MTL4CommandQueue> q = m4_q;
    const int apart = m4_apart;
    m4_apart = 0;
    if (told) atomic_store(&m4_serial, value);
    else m4_settle();
    VictoryM4Sent *sent = begun ?: [VictoryM4Sent new];
    if (begun) {
        // (Its first parts may have ended, and are counted on m4_fed. With none left, `m4_cut_off`, this may be its end.)
        const int more = parts - 1;
        const u64 serial = value;
        NSMutableArray *const all = handlers;
        on_queue(m4_fed, ^{
            sent->serial = serial;
            sent->handlers = all;
            sent->left += more;
            m4_told();
        });
    } else {
        sent->left = parts;
        sent->serial = value;
        sent->handlers = handlers;
        sent->apart = apart;
    }
    u64 show = 0;
    if (apart) {
        m4_show_sent();
        show = atomic_fetch_add(&m4_show_n, 1) + 1;
        [q signalEvent:m4_show_to value:show];
        q = m4_show_q;
        if (m4_due) [q waitForEvent:m4_xev value:m4_due]; // (and the title's queue still)
        [q waitForEvent:m4_show_to value:show];
    } else {
        if (!begun) on_queue(m4_fed, ^{ [m4_fifo addObject:sent]; });
        m4_after_shows(0);
        if (m4_due) { [q waitForEvent:m4_xev value:m4_due]; m4_due = 0; }
    }
    begun = nil;
    if (shown) [q waitForDrawable:shown];
    for (int i = 0; i < parts; i++) {
        id<MTLCommandBuffer> side = part[i].side;
        if (side) {
            const u64 out = part[i].out, seq = fc_sent(FC_UPSCALER);
            [q signalEvent:m4_xev value:part[i].in];
            on_done(side, ^(id<MTLCommandBuffer> done) {
                if (m4_xev.signaledValue < out) m4_xev.signaledValue = out;
                const double start = done.GPUStartTime, end = done.GPUEndTime;
                NSError *error = done.status == MTLCommandBufferStatusError ? done.error : nil;
                note_revoked(done);
                fc_done(seq, start, end);
                on_queue(m4_fed, ^{ m4_part_over(sent, start, end, error); });
            });
            [side commit];
            [q waitForEvent:m4_xev value:out];
            continue;
        }
        [self send:i to:q of:sent serial:value show:show];
    }
    if (told) [q signalEvent:told value:value];
    if (show) [q signalEvent:m4_show_over value:show];
    if (show && atomic_load(&m4_show_lost)) m4_shows_let_go(); // (lost while this one was encoded)
    if (shown) {
        [q signalDrawable:shown];
        if (hold > 0.0) [shown presentAfterMinimumDuration:hold];
        else [shown present];
    }
    m4_dirty = 1;
    parts = 0;
    if (atomic_load(&m4_fault)) m4_wake(); // (lost while this one was encoded)
}
- (void)drop
{
    [self close];
    m4_apart = 0;
    for (int i = 0; i < parts; i++) if (part[i].slot >= 0) dispatch_semaphore_signal(m4_ring[part[i].slot].free);
    parts = 0;
}
@end

// VICTORY_METAL4_FX: MetalFX's upscaler of Metal 4's own kind, encoded into the open command buffer between two of our encoders (the
// place, the empty encoder before it and the barrier after it are WinMac's, tools/metal/bridge/mtl4-fx.h and mtl4-cmd-submit.h).
// What it is given is what Metal 3's is given (K_UPSCALE), and it is made with the same description (`upscale_scaler`).
static __strong id m4_compiler; // id<MTL4Compiler>
static _Atomic int m4_fx_none;  // it is not to be had, or was refused
static char m4_fx_why[360];    // why (written before `m4_fx_none`)
static void m4_fx_refused(const char *why)
{
    static _Atomic int told;
    if (atomic_exchange(&told, 1)) return;
    snprintf(m4_fx_why, sizeof m4_fx_why, "%s", why);
    atomic_store(&m4_fx_none, 1);
    fprintf(stderr, "victory_metal: Metal 4: MetalFX stays on the Metal 3 queue, handed over to and back in every upscaled frame: %s\n", why);
}
static int m4_fx_on(void) { return atomic_load(&m4_on) && !atomic_load(&m4_fx_none); }
static id m4_fx_scaler(MTLFXTemporalScalerDescriptor *d)
{
    if (@available(macOS 26.0, *)) return m4_compiler ? [d newTemporalScalerWithDevice:device compiler:(id<MTL4Compiler>)m4_compiler] : nil;
    return nil;
}
// On a queue of its own, run to its end here: no frame waits for it, and it for none (so it is given no fence).
static NSString *m4_fx_first_run(id scaler, id<MTLTexture> colour, id<MTLTexture> depth, id<MTLTexture> motion, id<MTLTexture> picture)
{
    if (@available(macOS 26.0, *)) {
        id<MTL4CommandQueue> q = [device newMTL4CommandQueue];
        id<MTL4CommandAllocator> alloc = [device newCommandAllocator];
        id<MTL4CommandBuffer> cb = [device newCommandBuffer];
        id<MTLResidencySet> set = [device newResidencySetWithDescriptor:[MTLResidencySetDescriptor new] error:nil];
        if (!q || !alloc || !cb || !set) return @"no queue for its first run";
        const id<MTLAllocation> all[4] = { colour, depth, motion, picture };
        [set addAllocations:all count:4];
        [set commit];
        [q addResidencySet:set];
        [cb beginCommandBufferWithAllocator:alloc];
        id<MTL4FXTemporalScaler> s = scaler;
        s.fence = nil;
        [s encodeToCommandBuffer:cb];
        [cb endCommandBuffer];
        dispatch_semaphore_t over = dispatch_semaphore_create(0);
        __block NSError *error = nil;
        MTL4CommitOptions *o = [MTL4CommitOptions new];
        on_fed(o, ^(id<MTL4CommitFeedback> done) {
            error = done.error;
            dispatch_semaphore_signal(over);
        });
        const id<MTL4CommandBuffer> one[1] = { cb };
        [q commit:one count:1 options:o];
        if (dispatch_semaphore_wait(over, dispatch_time(DISPATCH_TIME_NOW, 20 * (int64_t)NSEC_PER_SEC))) {
            // (It may still run: what it names is kept for good.)
            static NSMutableArray *kept;
            static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
            os_unfair_lock_lock(&lock);
            if (!kept) kept = [NSMutableArray new];
            [kept addObjectsFromArray:@[ q, alloc, cb, set, scaler, colour, depth, motion, picture ]];
            os_unfair_lock_unlock(&lock);
            return @"its first run on textures of our own did not end within 20 s";
        }
        return error ? [NSString stringWithFormat:@"its first run on textures of our own failed: %@ code %ld, %@", error.domain, (long)error.code, error.localizedDescription] : nil;
    }
    return @"it needs macOS 26";
}
// `f`: the fence `submit` names, whose work it waits for and which it updates. A fence is all it takes, and one says nothing of the
// caches of memory that textures share (the title's targets lie in one heap, VICTORY_METAL_ALIAS_SHARE), so with OVERLAP too an
// encoder before it waits for the whole queue and has them written back. (It has a command, for Apple says nothing of the stages of
// an encoder that has none.) The fence it is to be given, or nil where the command buffer cannot be sent.
API_AVAILABLE(macos(26.0))
static id<MTLFence> m4_fx_before(id<MTLFence> f)
{
    const unsigned bit = m4_fence_bit(f);
    m4_compute_ends();
    if (m4_fit()) m4_owe |= M4_OWE_READ;
    else m4_whole = 1;
    m4_compute_begins(bit);
    m4_owe &= ~(unsigned)M4_OWE_READ;
    if (!m4_c.enc) return nil;
    m4_before(MTLStageBlit);
    [(id<MTL4ComputeCommandEncoder>)m4_c.enc fillBuffer:m4_war range:NSMakeRange(48, 16) value:0];
    m4_c.updates |= bit;
    m4_compute_ends();
    if (m4_fit()) m4_owe |= M4_OWE_FX;
    else m4_whole = 1; // (the next encoder, ours that takes the picture on, waits for the queue, as WinMac's does)
    return m4_fence[__builtin_ctz(bit)];
}
static void m4_fx_encode(id scaler, id<MTLFence> f)
{
    if (@available(macOS 26.0, *)) {
        const id<MTLFence> given = m4_fx_before(f);
        if (!given) return;
        id<MTL4FXTemporalScaler> s = scaler;
        s.fence = given;
        [s encodeToCommandBuffer:(id<MTL4CommandBuffer>)m4_cb];
        atomic_fetch_add_explicit(&m4_n_fx, 1, memory_order_relaxed);
    }
}
API_AVAILABLE(macos(26.0))
static void m4_fx_init(void)
{
    if (!m4_flag("VICTORY_METAL4_FX", 1)) { m4_fx_refused("VICTORY_METAL4_FX=0"); return; }
    if (![MTLFXTemporalScalerDescriptor supportsMetal4FX:device]) { m4_fx_refused("MetalFX has no upscaler of Metal 4's for this GPU"); return; }
    NSError *e = nil;
    m4_compiler = [device newCompilerWithDescriptor:[MTL4CompilerDescriptor new] error:&e];
    if (!m4_compiler) m4_fx_refused(e.localizedDescription.UTF8String ?: "no Metal 4 compiler was given");
}

// VICTORY_METAL4_FG: MetalFX's frame interpolator of Metal 4's own kind (VICTORY_FRAMEGEN=metalfx), asked for by the first frame that
// is to be made and not before. All under submit_lock but `m4_fi_made` and `m4_fi_refused`.
static _Atomic int m4_fi_none; // it is not to be had
static char m4_fi_why[360];    // why (written before `m4_fi_none`)
static int m4_fg(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL4_FG", 1);
    return on;
}
static void m4_fi_refused(const char *why)
{
    static _Atomic int told;
    if (atomic_exchange(&told, 1)) return;
    snprintf(m4_fi_why, sizeof m4_fi_why, "%s", why);
    atomic_store(&m4_fi_none, 1);
    fprintf(stderr, "victory_metal: Metal 4: MetalFX's frame interpolator stays on the Metal 3 queue: %s\n", why);
}
static const char *m4_fi_reason(void) { return atomic_load(&m4_fi_none) ? m4_fi_why : "MetalFX's frame interpolator"; }
static int m4_fi_on(void)
{
    if (!atomic_load(&m4_on)) return 0;
    static int asked;
    if (!asked) {
        asked = 1;
        if (!m4_fg()) m4_fi_refused("VICTORY_METAL4_FG=0");
        else if (@available(macOS 26.0, *)) {
            NSError *e = nil;
            if (![MTLFXFrameInterpolatorDescriptor supportsMetal4FX:device]) m4_fi_refused("MetalFX has no frame interpolator of Metal 4's for this GPU");
            else if (!m4_compiler && !(m4_compiler = [device newCompilerWithDescriptor:[MTL4CompilerDescriptor new] error:&e]))
                m4_fi_refused(e.localizedDescription.UTF8String ?: "no Metal 4 compiler was given");
        }
    }
    return !atomic_load(&m4_fi_none);
}
static id m4_fi_made(id description)
{
    if (@available(macOS 26.0, *)) return [(MTLFXFrameInterpolatorDescriptor *)description newFrameInterpolatorWithDevice:device compiler:(id<MTL4Compiler>)m4_compiler];
    return nil;
}
static void m4_fi_encode(id interpolator, id<MTLFence> f)
{
    if (@available(macOS 26.0, *)) {
        const id<MTLFence> given = m4_fx_before(f);
        if (!given) return;
        id<MTL4FXFrameInterpolator> i = interpolator;
        i.fence = given;
        [i encodeToCommandBuffer:(id<MTL4CommandBuffer>)m4_cb];
    }
}

// The command buffer `submit` encodes into (under submit_lock), or nil: Metal 3 it is.
static id m4_commands(void)
{
    if (!atomic_load(&m4_on)) return nil;
    if (@available(macOS 26.0, *)) {
        VictoryM4Commands *c = [VictoryM4Commands new];
        m4_bad = 0;
        memset(&m4_at, 0, sizeof m4_at);
        if (m4_due) m4_whole = 1;
        m4_owe |= M4_OWE_EDGE;
        m4_ours = 0;
        m4_apart = 0;
        return [c open] ? c : nil;
    }
    return nil;
}
// One of ours, of kind M4_FELL_PRESENT or M4_FELL_GENERATOR.
static __strong id m4_layer_set; // id<MTLResidencySet>: the layer's, on the presents' queue
// The drawables are resident by the layer's set, which changes with its device alone: that set on queue `q`, in place of `*kept`.
// Whether there is one (or no layer, in tests).
API_AVAILABLE(macos(26.0))
static int m4_layer_on(id<MTL4CommandQueue> q, __strong id *kept)
{
    if (!layer) return 1;
    id<MTLResidencySet> set = layer.residencySet;
    if (!set) return 0;
    if (set != *kept) {
        if (*kept) [q removeResidencySet:(id<MTLResidencySet>)*kept];
        [q addResidencySet:set];
        *kept = set;
    }
    return 1;
}
static int m4_presents(void)
{
    static int on = -1;
    if (on < 0) on = m4_flag("VICTORY_METAL4_PRESENT", 1);
    return on;
}
static id m4_own_commands(int kind)
{
    if (!atomic_load(&m4_on)) return nil;
    if (kind == M4_FELL_PRESENT && !m4_presents()) return nil;
    if (kind == M4_FELL_GENERATOR && !m4_fg()) return nil;
    if (@available(macOS 26.0, *)) {
        if (kind == M4_FELL_PRESENT && !m4_layer_on((id<MTL4CommandQueue>)m4_show_q, &m4_layer_set)) {
            m4_fell(kind, "the layer has no residency set");
            return nil;
        }
        VictoryM4Commands *c = m4_commands();
        if (c) { c->own = kind; m4_ours = 1; m4_apart = kind == M4_FELL_PRESENT; }
        return c;
    }
    return nil;
}
// A test's, encoded and ordered as the title's are.
static id m4_test_commands(void)
{
    if (@available(macOS 26.0, *)) {
        VictoryM4Commands *c = m4_commands();
        if (c) c->own = M4_FELL_OTHER;
        return c;
    }
    return nil;
}
// A pass's description of Metal 4's own kind, to be filled in; nil: Metal 3's is to be made, which is then carried over (what is so
// without VICTORY_METAL4_LEAN).
static id m4_pass_made(void)
{
    if (@available(macOS 26.0, *)) return [MTL4RenderPassDescriptor new];
    return nil;
}
// `submit`'s, for the pass `o` (K_PASS's operands), under submit_lock: with VICTORY_METAL4_LEAN one description kept for every pass
// (Metal takes what it says when the encoder is made). What `submit` sets for any pass, and for any attachment that is there, it sets
// anew: texture, level, the actions, the clear value; the size and the samples. All else that the pass before was given is put back here
// to what a new description has. (It keeps the last pass's textures until the next one's.)
static id m4_pass_new(const u64 *o)
{
    static id kept;
    static u64 was[52]; // the operands of the pass before
    if (!m4_lean()) return nil;
    if (@available(macOS 26.0, *)) {
        if (!kept) kept = m4_pass_made();
        __unsafe_unretained MTL4RenderPassDescriptor *d = kept;
        for (int i = 0; i < 8; i++) {
            const u64 *a = was + 5 * i;
            if (!a[0]) continue;
            __unsafe_unretained MTLRenderPassColorAttachmentDescriptor *c = d.colorAttachments[i];
            if (!o[5 * i]) c.texture = nil;
            if (a[1] >> 16 & 0xffff) { c.slice = 0; c.depthPlane = 0; } // (`submit` sets one of the two, by the texture)
        }
        if (was[40] && !o[40]) d.depthAttachment.texture = nil;
        if (was[44] && !o[44]) d.stencilAttachment.texture = nil;
        if (was[51] > 1) d.renderTargetArrayLength = 0;
        if (d.tileWidth) { d.tileWidth = 0; d.tileHeight = 0; }
        if (d.visibilityResultBuffer) d.visibilityResultBuffer = nil;
        memcpy(was, o, sizeof was);
        return d;
    }
    return nil;
}
static u64 m4_alias_only_fences(int off) { m4_alias_off = off; return atomic_load(&m4_n_alias) + atomic_load(&m4_n_flushed); }
// Whether it can be sent as it was encoded.
static int m4_good(id c)
{
    (void)c;
    return !m4_bad && atomic_load(&m4_on);
}
static id<MTLCommandBuffer> m4_side(id c)
{
    m4_fell(M4_FELL_FX, m4_fx_why[0] ? m4_fx_why : "Metal 4 was left while the command buffer was encoded");
    if (@available(macOS 26.0, *)) return [(VictoryM4Commands *)c sideBegins];
    return nil;
}
static int m4_side_over(id c)
{
    if (@available(macOS 26.0, *)) return [(VictoryM4Commands *)c sideEnds];
    return 0;
}
// It is not sent. `again`: for what this file does not know, so Metal 4 is left, and the caller encodes it on Metal 3. (What
// the passes' geometry fences of Metal 3 were armed for ran on Metal 4 and is waited for by the event.)
static void m4_drop(id c, int again)
{
    if (@available(macOS 26.0, *)) [(VictoryM4Commands *)c drop];
    if (!again) return;
    m4_leave(0, m4_bad ? m4_why : "a command buffer was being encoded when it was left");
    pfence_armed[0] = pfence_armed[1] = 0;
    if (cqa_on) cqa_need[0] = cqa_need[1] = 1;
}

// VICTORY_METAL4_EARLY, at a pass that opens an encoder, `at` of the stream's `words` words read: whether what is encoded is to be sent
// now. Not where the GPU has more to do than what it is at (a cut would win nothing), where little is left to encode, behind an
// upscaling by the Metal 3 queue, or with the ring in use (the title's next command buffer would wait for a slot).
static int m4_early_due(id c, u64 at, u64 words)
{
    const u64 least = m4_early_ns();
    if (!least || !c || !m4_good(c)) return 0;
    if (@available(macOS 26.0, *)) {
        VictoryM4Commands *m = c;
        const int always = least == 1;
        if (m->parts != 1 || m->own || m4_cur < 0 || m4_at.passes + m4_at.computes == m->since_encoders) return 0;
        if (!always) {
            if (m->cuts >= M4_EARLY_MOST) return 0;
            const u64 took = now_ns() - m->since;
            if (took < least || at <= m->since_word) return 0;
            // (The rest, at the pace so far, is to take half as long at least.)
            if ((double)(words - at) * (double)took < (double)(at - m->since_word) * (double)least * 0.5) return 0;
            if (atomic_load(&m4_flying) > 1) { atomic_fetch_add_explicit(&m4_n_early_busy, 1, memory_order_relaxed); return 0; }
        }
        // (The slot `open` will take, one a present still has passed by as there; taken again there: slots are taken under submit_lock alone.)
        int room = 0;
        for (int i = 0; i < M4_RING && !room; i++) {
            struct m4_slot *const s = &m4_ring[(m4_next + (u64)i) % (u64)M4_RING];
            room = dispatch_semaphore_wait(s->free, DISPATCH_TIME_NOW) == 0;
            if (room) dispatch_semaphore_signal(s->free);
            else if (!s->shows) break;
        }
        if (!room) { atomic_fetch_add_explicit(&m4_n_early_full, 1, memory_order_relaxed); return 0; }
        m->since_word = at;
        return 1;
    }
    return 0;
}
static int m4_early(id c)
{
    if (@available(macOS 26.0, *)) {
        VictoryM4Commands *m = c;
        atomic_fetch_add_explicit(&m4_n_early, 1, memory_order_relaxed);
        if (!m->noted++) atomic_fetch_add_explicit(&m4_n_early_of, 1, memory_order_relaxed);
        return [m early];
    }
    return 0;
}
static void m4_early_counts(u64 n[2]) { n[0] = atomic_load(&m4_n_early); n[1] = atomic_load(&m4_n_early_lost); }
static int m4_early_cuts(id c)
{
    if (@available(macOS 26.0, *)) return c ? ((VictoryM4Commands *)c)->cuts : 0;
    return 0;
}
// The rest of a command buffer of which parts were sent cannot be. Those run, so it is not encoded again on Metal 3: what it drew and
// wrote would come twice. The rest is left out, Metal 4 is left, and `submit` goes on to `commit`, which sends nothing more but signals
// the serial, behind the parts sent, so that nothing waits for ever. One picture may be wrong; the log says it.
static void m4_cut_off(id c, u64 at, u64 words)
{
    atomic_fetch_add(&m4_n_early_lost, 1);
    fprintf(stderr, "victory_metal: Metal 4: TAIL DROPPED at %.1f s, frame %llu: %d parts of command buffer %llu were sent (VICTORY_METAL4_EARLY), and the rest cannot be (word %llu of %llu): %s. "
            "This picture may be wrong\n", tl_now(), atomic_load(&present_no), m4_early_cuts(c), __atomic_load_n(&last_serial, __ATOMIC_ACQUIRE) + 1, at, words,
            m4_bad ? m4_why : atomic_load(&m4_on) ? "a command that is not known" : "Metal 4 was left meanwhile");
    m4_drop(c, 1);
}

API_AVAILABLE(macos(26.0))
static id m4_new_table(NSUInteger buffers, NSUInteger textures, BOOL strides)
{
    MTL4ArgumentTableDescriptor *d = [MTL4ArgumentTableDescriptor new];
    d.maxBufferBindCount = buffers;
    d.maxTextureBindCount = textures;
    d.initializeBindings = YES;
    d.supportAttributeStrides = strides;
    NSError *e = nil;
    id<MTL4ArgumentTable> t = [device newArgumentTableWithDescriptor:d error:&e];
    if (!t) fprintf(stderr, "victory_metal: Metal 4: no argument table: %s\n", e.localizedDescription.UTF8String ?: "?");
    return t;
}
// VICTORY_FRAMEGEN_READY=1: the pictures the generator's thread shows, each a command buffer on a queue of its own. Nothing orders it
// against the title's (what it reads the GPU is done with: fg_use), it takes no lock of the title's thread, and nothing of the
// objects above, which are the title's thread's. Made by the first picture. The generator's thread alone (or a test, which has none).
enum { M4_P_RING = 8, M4_P_BUFS = 4, M4_P_BYTES = 4096 };
static struct {
    __strong id q, layer_set, at[2];              // the queue, the layer's residency set on it, the argument tables (vertex, fragment)
    __strong id alloc[M4_P_RING], cb[M4_P_RING];
    __strong dispatch_semaphore_t free[M4_P_RING];
    __strong id<MTLBuffer> bytes[M4_P_RING];
    __strong NSMutableArray *out;                 // the pictures in flight (on m4_fed alone)
    u64 next;
} m4_p;
static _Atomic int m4_p_none; // the pictures go to Metal 3
static char m4_p_why[360];    // why (written before `m4_p_none`)
static void m4_p_lost(const char *why)
{
    static _Atomic int told;
    if (atomic_exchange(&told, 1)) return;
    snprintf(m4_p_why, sizeof m4_p_why, "%s", why);
    atomic_store(&m4_p_none, 1);
}
API_AVAILABLE(macos(26.0))
@interface VictoryM4Picture : NSObject {
@public
    __strong id<MTL4RenderCommandEncoder> enc;
    __strong id<MTLBuffer> bytes;
    u64 used;
    int bad;
}
@end
@implementation VictoryM4Picture
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s { return m4_signature(@protocol(MTLRenderCommandEncoder), s) ?: [super methodSignatureForSelector:s]; }
- (void)notKnown:(const char *)what
{
    char why[300];
    bad = 1;
    snprintf(why, sizeof why, "NOT KNOWN HERE: %s, in a picture of the frame generator's", what);
    m4_p_lost(why);
}
- (void)forwardInvocation:(NSInvocation *)i
{
    char what[200];
    snprintf(what, sizeof what, "-[MTLRenderCommandEncoder %s]", sel_getName(i.selector));
    [self notKnown:what];
    m4_answers_none(i);
}
- (void)setRenderPipelineState:(id<MTLRenderPipelineState>)p { [enc setRenderPipelineState:p]; }
- (void)setViewport:(MTLViewport)v { [enc setViewport:v]; }
- (void)setScissorRect:(MTLScissorRect)r { [enc setScissorRect:r]; }
- (void)setFragmentTexture:(id<MTLTexture>)t atIndex:(NSUInteger)i
{
    if (i >= M4_TEXS_R) { [self notKnown:"a fragment texture's place past the table"]; return; }
    m4_check(t);
    [(id<MTL4ArgumentTable>)m4_p.at[1] setTexture:t ? t.gpuResourceID : (MTLResourceID){0} atIndex:i];
}
- (void)table:(int)of bytes:(const void *)p length:(NSUInteger)n at:(NSUInteger)i
{
    const u64 need = (n + 15) & ~15ull;
    if (i >= M4_P_BUFS || used + need > bytes.length) { [self notKnown:"more bytes than there is room for"]; return; }
    memcpy((uint8_t *)bytes.contents + used, p, n);
    [(id<MTL4ArgumentTable>)m4_p.at[of] setAddress:bytes.gpuAddress + used atIndex:i];
    used += need;
}
- (void)setVertexBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { [self table:0 bytes:p length:n at:i]; }
- (void)setFragmentBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { [self table:1 bytes:p length:n at:i]; }
- (void)drawPrimitives:(MTLPrimitiveType)t vertexStart:(NSUInteger)s vertexCount:(NSUInteger)n { [enc drawPrimitives:t vertexStart:s vertexCount:n]; }
- (void)endEncoding { [enc endEncoding]; enc = nil; }
@end
// A picture has ended (on m4_fed), once.
static void m4_p_over(VictoryM4Sent *s, double start, double end, NSError *error)
{
    if (!s->left) return;
    s->left = 0;
    [m4_p.out removeObjectIdenticalTo:s];
    VictoryM4Done *d = [VictoryM4Done new];
    d.status = error ? MTLCommandBufferStatusError : MTLCommandBufferStatusCompleted;
    d.error = error;
    d.GPUStartTime = start;
    d.GPUEndTime = end;
    d.busy = end - start;
    for (MTLCommandBufferHandler h in s->handlers) h((id<MTLCommandBuffer>)(id)d);
}
API_AVAILABLE(macos(26.0))
@interface VictoryM4PictureCommands : NSObject {
@public
    int slot;
    __strong VictoryM4Picture *e;
    __strong NSMutableArray *handlers;
    __strong id<MTLDrawable> shown;
    double hold; // s: the least time the drawable stays, or 0
    int bad;
}
@end
@implementation VictoryM4PictureCommands
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s { return m4_signature(@protocol(MTLCommandBuffer), s) ?: [super methodSignatureForSelector:s]; }
- (void)forwardInvocation:(NSInvocation *)i
{
    char why[300];
    bad = 1;
    snprintf(why, sizeof why, "NOT KNOWN HERE: -[MTLCommandBuffer %s], for a picture of the frame generator's", sel_getName(i.selector));
    m4_p_lost(why);
    m4_answers_none(i);
}
- (id)renderCommandEncoderWithDescriptor:(MTLRenderPassDescriptor *)p
{
    MTL4RenderPassDescriptor *d = [MTL4RenderPassDescriptor new];
    m4_check(p.colorAttachments[0].texture);
    d.colorAttachments[0] = p.colorAttachments[0];
    e = [VictoryM4Picture new];
    e->bytes = m4_p.bytes[slot];
    e->enc = [(id<MTL4CommandBuffer>)m4_p.cb[slot] renderCommandEncoderWithDescriptor:d];
    if (!e->enc) [e notKnown:"no render encoder was given"];
    [e->enc setArgumentTable:(id<MTL4ArgumentTable>)m4_p.at[0] atStages:MTLRenderStageVertex];
    [e->enc setArgumentTable:(id<MTL4ArgumentTable>)m4_p.at[1] atStages:MTLRenderStageFragment];
    return e;
}
- (void)addCompletedHandler:(MTLCommandBufferHandler)h
{
    if (!handlers) handlers = [NSMutableArray new];
    [handlers addObject:[h copy]];
}
- (void)presentDrawable:(id<MTLDrawable>)d { shown = d; hold = 0; }
- (void)presentDrawable:(id<MTLDrawable>)d afterMinimumDuration:(CFTimeInterval)s { shown = d; hold = s; }
- (void)commit
{
    id<MTL4CommandQueue> q = m4_p.q;
    [(id<MTL4CommandBuffer>)m4_p.cb[slot] endCommandBuffer];
    m4_settle();
    VictoryM4Sent *sent = [VictoryM4Sent new];
    sent->left = 1;
    sent->handlers = handlers;
    on_queue(m4_fed, ^{ [m4_p.out addObject:sent]; });
    dispatch_semaphore_t slot_free = m4_p.free[slot];
    MTL4CommitOptions *o = [MTL4CommitOptions new];
    const struct wk_note woken = wk_sending(0); // (VICTORY_METAL_WAKE)
    on_fed(o, ^(id<MTL4CommitFeedback> f) {
        const double start = f.GPUStartTime, end = f.GPUEndTime;
        NSError *error = f.error;
        wk_ended(woken, start, end);
        dispatch_semaphore_signal(slot_free);
        on_queue(m4_fed, ^{
            if (error && m4_iogpu_code(error, 0) != 5) { // (5: another's victim)
                char why[360];
                snprintf(why, sizeof why, "a picture of the frame generator's failed on its Metal 4 queue: %s code %ld, IOGPU %ld (%s)", error.domain.UTF8String ?: "?",
                         (long)error.code, m4_iogpu_code(error, 0), error.localizedDescription.UTF8String ?: "?");
                m4_p_lost(why);
                // (A lost queue may tell of nothing more, and the slots of the pictures behind this one wait to be let go.)
                if (error.code == (NSInteger)MTL4CommandQueueErrorAccessRevoked)
                    for (VictoryM4Sent *s in [m4_p.out copy]) if (s != sent) m4_p_over(s, 0, 0, error);
            }
            m4_p_over(sent, start, end, error);
        });
    });
    if (shown) [q waitForDrawable:shown];
    const id<MTL4CommandBuffer> one[1] = { (id<MTL4CommandBuffer>)m4_p.cb[slot] };
    [q commit:one count:1 options:o];
    if (!shown) return;
    [q signalDrawable:shown];
    if (hold > 0.0) [shown presentAfterMinimumDuration:hold];
    else [shown present];
}
@end
API_AVAILABLE(macos(26.0))
static const char *m4_p_make(void)
{
    id<MTL4CommandQueue> q = [device newMTL4CommandQueue];
    if (!q) return "no Metal 4 queue was given for the frame generator's pictures";
    for (int i = 0; i < 2; i++) if (!(m4_p.at[i] = m4_new_table(M4_P_BUFS, i ? M4_TEXS_R : 0, NO))) return "no argument table was given for the frame generator's pictures";
    for (int i = 0; i < M4_P_RING; i++) {
        m4_p.alloc[i] = [device newCommandAllocator];
        m4_p.cb[i] = [device newCommandBuffer];
        m4_p.free[i] = dispatch_semaphore_create(1);
        m4_p.bytes[i] = lg_buffer(LG_SCRATCH, M4_P_BYTES, MTLResourceStorageModeShared | MTLResourceHazardTrackingModeUntracked);
        if (!m4_p.alloc[i] || !m4_p.cb[i] || !m4_p.free[i] || !m4_p.bytes[i]) return "no command buffers were given for the frame generator's pictures";
    }
    m4_p.out = [NSMutableArray new];
    [q addResidencySet:residency];
    m4_p.q = q;
    fprintf(stderr, "victory_metal: Metal 4: the frame generator's pictures go to a queue of their own (VICTORY_FRAMEGEN_READY=1)\n");
    return NULL;
}
static id m4_picture_commands(void)
{
    if (!atomic_load(&m4_on)) return nil;
    if (@available(macOS 26.0, *)) {
        if (!m4_presents()) m4_p_lost("VICTORY_METAL4_PRESENT=0");
        if (!m4_p.q && !atomic_load(&m4_p_none)) {
            const char *why = m4_p_make();
            if (why) m4_p_lost(why);
        }
        if (!atomic_load(&m4_p_none) && !m4_layer_on((id<MTL4CommandQueue>)m4_p.q, &m4_p.layer_set)) m4_p_lost("the layer has no residency set");
        const int slot = (int)(m4_p.next % M4_P_RING);
        if (!atomic_load(&m4_p_none) && dispatch_semaphore_wait(m4_p.free[slot], dispatch_time(DISPATCH_TIME_NOW, 2 * (int64_t)NSEC_PER_SEC)))
            m4_p_lost("none of the command buffers for the frame generator's pictures came free within 2 s");
        if (atomic_load(&m4_p_none)) {
            m4_fell(M4_FELL_PRESENT, m4_p_why);
            return nil;
        }
        m4_p.next++;
        [(id<MTL4CommandAllocator>)m4_p.alloc[slot] reset];
        [(id<MTL4CommandBuffer>)m4_p.cb[slot] beginCommandBufferWithAllocator:(id<MTL4CommandAllocator>)m4_p.alloc[slot]];
        VictoryM4PictureCommands *c = [VictoryM4PictureCommands new];
        c->slot = slot;
        return c;
    }
    return nil;
}
static int m4_picture_good(id c)
{
    if (@available(macOS 26.0, *)) return !((VictoryM4PictureCommands *)c)->bad && !((VictoryM4PictureCommands *)c)->e->bad;
    return 0;
}
static void m4_picture_drop(id c)
{
    if (@available(macOS 26.0, *)) {
        VictoryM4PictureCommands *p = c;
        [(id<MTL4CommandBuffer>)m4_p.cb[p->slot] endCommandBuffer];
        dispatch_semaphore_signal(m4_p.free[p->slot]);
    }
}

// What stands in the way of Metal 4 here, or NULL when all of it is made.
API_AVAILABLE(macos(26.0))
static const char *m4_make(void)
{
    if (![device supportsFamily:MTLGPUFamilyMetal4]) return "this GPU has no Metal 4";
    id<MTL4CommandQueue> q = [device newMTL4CommandQueue];
    m4_show_q = [device newMTL4CommandQueue];
    m4_xev = [device newSharedEvent];
    m4_show_to = [device newSharedEvent];
    m4_show_over = [device newSharedEvent];
    if (!q || !m4_xev || !m4_show_q || !m4_show_to || !m4_show_over) return "no Metal 4 queue or event was given";
    for (int i = 0; i < M4_FENCES; i++) if (!(m4_fence[i] = [device newFence])) return "no fence was given";
    m4_at_c = m4_new_table(M4_BUFS_C, M4_TEXS_C, NO);
    for (int i = 0; i < 4; i++) m4_at_r[i] = m4_new_table(M4_BUFS_R, i == M4_FRAGMENT ? M4_TEXS_R : 0, i == M4_VERTEX);
    if (!m4_at_c || !m4_at_r[0] || !m4_at_r[1] || !m4_at_r[2] || !m4_at_r[3]) return "no argument table was given";
    if (m4_early_ns()) M4_RING = M4_RING_ALL;
    for (int i = 0; i < M4_RING; i++) {
        struct m4_slot *s = &m4_ring[i];
        s->alloc = [device newCommandAllocator];
        s->cb = [device newCommandBuffer];
        s->free = dispatch_semaphore_create(1);
        s->bytes = lg_buffer(LG_SCRATCH, M4_BYTES, MTLResourceStorageModeShared | MTLResourceHazardTrackingModeUntracked);
        if (!s->alloc || !s->cb || !s->free || !s->bytes) return "no ring of command buffers could be made";
    }
    m4_war = lg_buffer(LG_HELPERS, 64, MTLResourceStorageModePrivate | MTLResourceHazardTrackingModeUntracked);
    if (!m4_war) return "no memory";
    wk_make();
    m4_fed = dispatch_queue_create("victory.metal4.fed", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INTERACTIVE, 0));
    m4_fifo = [NSMutableArray new];
    m4_compute_object = [VictoryM4Compute new];
    m4_blit_object = [VictoryM4Blit new];
    m4_render_object = [VictoryM4Render new];
    // Each fence is updated once before anything waits for it, on either queue: a present may come before any title work.
    id<MTL4CommandBuffer> cb = m4_ring[0].cb;
    [cb beginCommandBufferWithAllocator:(id<MTL4CommandAllocator>)m4_ring[0].alloc];
    id<MTL4ComputeCommandEncoder> e = [cb computeCommandEncoder];
    if (!e) { [cb endCommandBuffer]; return "no compute encoder was given"; }
    for (int i = 0; i < M4_FENCES; i++) [e updateFence:m4_fence[i] afterEncoderStages:M4_CE_STAGES];
    [e endEncoding];
    [cb endCommandBuffer];
    id<MTLCommandBuffer> first = [queue commandBuffer];
    id<MTLBlitCommandEncoder> b = [first blitCommandEncoder];
    [b updateFence:fence];
    [b updateFence:gfence];
    [b updateFence:cfence];
    [b endEncoding];
    [first commit];
    [q addResidencySet:residency];
    [(id<MTL4CommandQueue>)m4_show_q addResidencySet:residency];
    dispatch_semaphore_t slot_free = m4_ring[0].free;
    dispatch_semaphore_wait(slot_free, DISPATCH_TIME_NOW);
    MTL4CommitOptions *o = [MTL4CommitOptions new];
    on_fed(o, ^(id<MTL4CommitFeedback> f) {
        if (f.error) fprintf(stderr, "victory_metal: Metal 4: its first command buffer failed: %s\n", f.error.localizedDescription.UTF8String ?: "?");
        dispatch_semaphore_signal(slot_free);
    });
    const id<MTL4CommandBuffer> one[1] = { cb };
    [q commit:one count:1 options:o];
    m4_next = 1;
    m4_q = q;
    return NULL;
}
// Once, at the end of init's making (the device, the Metal 3 queue, the fences and the residency set are there).
static void m4_init(void)
{
    if (!m4_flag("VICTORY_METAL4_CMD", 0)) {
        if (wk_asked()) fprintf(stderr, "victory_metal: VICTORY_METAL_WAKE=1 does nothing: it needs VICTORY_METAL4_CMD=1\n");
        return;
    }
    const char *why = "it needs macOS 26";
    if (@available(macOS 26.0, *)) {
        atomic_store(&m4_owns, 1);
        const char *apart = getenv("VICTORY_METAL_COMPUTE_APART");
        why = detach_on() ? "VICTORY_METAL_RESIDENCY_DETACH=1 keeps the residency set off the queue, and Metal 4 has no other"
            : apart && !strcmp(apart, "1") ? "it does not go with VICTORY_METAL_COMPUTE_APART=1"
            : m4_make();
    }
    if (why) {
        fprintf(stderr, "victory_metal: command path: Metal 3 (VICTORY_METAL4_CMD=1, but %s)\n", why);
        return;
    }
    if (@available(macOS 26.0, *)) m4_fx_init();
    atomic_store(&m4_on, 1);
    if (m4_early_ns() == 1) fprintf(stderr, "victory_metal: Metal 4: VICTORY_METAL4_EARLY=1 with VICTORY_METAL4_EARLY_US=0: the title's command buffers are cut at every pass (for tests)\n");
    else if (m4_early_ns()) fprintf(stderr, "victory_metal: Metal 4: VICTORY_METAL4_EARLY=1: a command buffer of the title's is sent in parts, each once %.2f ms were encoded into it, %d cuts at most\n",
                                    (double)m4_early_ns() * 1e-6, M4_EARLY_MOST);
    fprintf(stderr, "victory_metal: command path: Metal 4 (VICTORY_METAL4_CMD=1; a ring of %d; %s; halt on a fault %s; a wait of %d s at most; "
            "MetalFX %s; presents %s; the frame generator, where there is one, %s; it is left for Metal 3 with a line \"Metal 4: LEFT\")\n", M4_RING,
            m4_fit() ? "VICTORY_METAL4_OVERLAP=1: each fence by the stages named; VICTORY_METAL4_FIT=1" : m4_overlap() ? "VICTORY_METAL4_OVERLAP=1: each fence by the stages named" : "every encoder waits with all stages for all before it",
            m4_halts() ? "on" : "OFF", m4_wait_secs(), m4_fx_on() ? "in Metal 4's command buffers (VICTORY_METAL4_FX)" : "on the Metal 3 queue",
            m4_presents() ? "on a Metal 4 queue of their own (VICTORY_METAL4_PRESENT)" : "on the Metal 3 queue", m4_fg() ? "on Metal 4 (VICTORY_METAL4_FG)" : "on the Metal 3 queue");
}
#else
// An SDK older than macOS 26's: Metal 3 alone.
static void own_resident(id<MTLAllocation> a) { (void)a; }
static void own_left(id a) { (void)a; }
static double gpu_seconds(id<MTLCommandBuffer> done) { return done.GPUEndTime - done.GPUStartTime; }
static void own_once(id<MTLAllocation> a) { (void)a; }
static void own_replaced(id a) { (void)a; }
static void m4_watch(void) {}
static void m4_to_m3(id<MTLCommandBuffer> c) { (void)c; }
static void m4_from_m3(id<MTLCommandBuffer> c, int kind, const char *what) { (void)kind; (void)what; fc_sending(c, FC_OTHER); }
static void m4_frame(void) {}
static void m4_total(void) {}
static void m4_waits(u64 n[7]) { memset(n, 0, 7 * sizeof n[0]); }
static void m4_let_go(id object) { (void)object; }
static id m4_commands(void) { return nil; }
static id m4_own_commands(int kind) { (void)kind; return nil; }
static void m4_placed(id<MTLTexture> t, u64 bytes) { (void)t; (void)bytes; }
static id m4_test_commands(void) { return nil; }
static u64 m4_far(void) { return 0; }
static int m4_lean(void) { return 0; }
static id m4_pass_new(const u64 *o) { (void)o; return nil; }
static void m4_kernel_offset(NSUInteger offset, NSUInteger i) { (void)offset; (void)i; }
static void m4_kernel_at(id c, id<MTLBuffer> b, NSUInteger offset, MTLSize threads) { (void)c; (void)b; (void)offset; (void)threads; }
static void m4_vertex_offset(NSUInteger o, NSUInteger i) { (void)o; (void)i; }
static void m4_fragment_offset(NSUInteger o, NSUInteger i) { (void)o; (void)i; }
static void m4_draw(MTLPrimitiveType t, NSUInteger s, NSUInteger n, NSUInteger k, NSUInteger b) { (void)t; (void)s; (void)n; (void)k; (void)b; }
static void m4_draw_at(MTLPrimitiveType t, id<MTLBuffer> b, NSUInteger o) { (void)t; (void)b; (void)o; }
static void m4_draw_indexed(MTLPrimitiveType t, NSUInteger n, MTLIndexType it, id<MTLBuffer> ib, NSUInteger io, NSUInteger k, NSInteger bv, NSUInteger bi) { (void)t; (void)n; (void)it; (void)ib; (void)io; (void)k; (void)bv; (void)bi; }
static void m4_draw_indexed_at(MTLPrimitiveType t, MTLIndexType it, id<MTLBuffer> ib, NSUInteger io, id<MTLBuffer> b, NSUInteger o) { (void)t; (void)it; (void)ib; (void)io; (void)b; (void)o; }
static u64 m4_alias_only_fences(int off) { (void)off; return 0; }
static int m4_good(id c) { (void)c; return 1; }
static void m4_settle(void) {}
static void wk_begin(void) {}
static void wk_soon(void) {}
static void wk_counts(u64 n[5]) { memset(n, 0, 5 * sizeof n[0]); }
static int m4_early_due(id c, u64 at, u64 words) { (void)c; (void)at; (void)words; return 0; }
static int m4_early(id c) { (void)c; return 0; }
static int m4_early_cuts(id c) { (void)c; return 0; }
static void m4_early_counts(u64 n[2]) { n[0] = n[1] = 0; }
static void m4_cut_off(id c, u64 at, u64 words) { (void)c; (void)at; (void)words; }
static id<MTLCommandBuffer> m4_side(id c) { (void)c; return nil; }
static int m4_side_over(id c) { (void)c; return 0; }
static void m4_drop(id c, int again) { (void)c; (void)again; }
static int m4_fi_on(void) { return 0; }
static id m4_fi_made(id description) { (void)description; return nil; }
static void m4_fi_refused(const char *why) { (void)why; }
static const char *m4_fi_reason(void) { return ""; }
static void m4_fi_encode(id i, id<MTLFence> f) { (void)i; (void)f; }
static id m4_picture_commands(void) { return nil; }
static int m4_picture_good(id c) { (void)c; return 1; }
static void m4_picture_drop(id c) { (void)c; }
static int m4_fx_on(void) { return 0; }
static id m4_fx_scaler(MTLFXTemporalScalerDescriptor *d) { (void)d; return nil; }
static NSString *m4_fx_first_run(id s, id<MTLTexture> c, id<MTLTexture> d, id<MTLTexture> m, id<MTLTexture> p) { (void)s; (void)c; (void)d; (void)m; (void)p; return @""; }
static void m4_fx_refused(const char *why) { (void)why; }
static void m4_fx_encode(id s, id<MTLFence> f) { (void)s; (void)f; }
static void m4_init(void)
{
    const char *v = getenv("VICTORY_METAL4_CMD");
    if (v && *v && strcmp(v, "0")) fprintf(stderr, "victory_metal: command path: Metal 3 (VICTORY_METAL4_CMD=1, but this bridge was built with an SDK older than macOS 26's)\n");
}
#endif
OBJC
