#!/bin/sh
# Part of the Metal bridge's Objective-C source (tools/macos/metal-bridge.sh),
# printed in its place there, right after the headers: what differs with the
# processor the library is built for. For x86_64 (Wine under Rosetta) every
# name here is the plain call it stands for. For arm64
# (VICTORY_BRIDGE_ARCH=arm64: an ARM64 Wine, the title's x86-64 code run by
# Apple's CrossArchitecture) see below. tools/macos/tests/bridge-order.sh
# checks that the bridge starts its threads and blocks through these names.
cat <<'OBJC'
#if defined(__aarch64__)
// After HybridMac by bobaknabe (tools/macos/metal-bridge.sh there, GPL-3.0-or-later, NOTICE.txt), changed.
//
// Memory order. Under Rosetta every thread of the process sees another's writes in the order they were made, as x86
// has it. A native thread does not, unless the kernel is asked: the title's threads are (Apple's translator does it for
// each thread Wine starts), the threads and blocks of this library are only by the call below. It stays on the thread,
// blocks of the pools after it included (measured 26 December 2026, M1 Max: a flag seen new and its data old 2,000 to
// 16,000 times in some million without the call, never with it, on threads of our own, the global queue's and those
// Metal runs its handlers on). So every thread and block of ours begins through one of the names here, and a lock
// taken on a thread that did not is counted: the count is to be 0 (arm_side; the line at the process's end).
#include <mach/mach_traps.h>
#include <sys/mman.h>
#include <time.h>
static _Atomic uint64_t order_threads, order_refused, order_unseen;
static __thread int order_here; // 1: asked for and given; 2: Wine's thread, which has it; -1: refused; 0: not asked
static __attribute__((noinline, cold)) void x86_order_first(void)
{
    const kern_return_t kr = thread_set_x86_64_compat(1);
    order_here = kr ? -1 : 1;
    if (kr) {
        if (atomic_fetch_add(&order_refused, 1) < 8)
            fprintf(stderr, "victory_metal: ARM64: x86 memory order REFUSED on a thread of the bridge (%d): its data may be read too early\n", kr);
    } else if (atomic_fetch_add(&order_threads, 1) == 0) {
        fprintf(stderr, "victory_metal: ARM64 bridge: x86 memory order is asked for on its own threads and blocks: given\n");
    }
}
static inline void x86_order(void) { if (__builtin_expect(!order_here, 0)) x86_order_first(); }
static __attribute__((noinline, cold)) void order_missed(void)
{
    if (atomic_fetch_add(&order_unseen, 1) < 8)
        fprintf(stderr, "victory_metal: ARM64: a block of the bridge runs without x86 memory order (from %p)\n", __builtin_return_address(0));
}
static inline void order_seen(void) { if (__builtin_expect(!order_here, 0)) order_missed(); }
#define os_unfair_lock_lock(l) (order_seen(), (os_unfair_lock_lock)(l))
#define pthread_mutex_lock(l) (order_seen(), (pthread_mutex_lock)(l))
#define pthread_rwlock_rdlock(l) (order_seen(), (pthread_rwlock_rdlock)(l))
#define pthread_rwlock_wrlock(l) (order_seen(), (pthread_rwlock_wrlock)(l))

static void on_queue(dispatch_queue_t q, dispatch_block_t b) { dispatch_async(q, ^{ x86_order(); b(); }); }
static void on_queue_after(dispatch_time_t when, dispatch_queue_t q, dispatch_block_t b) { dispatch_after(when, q, ^{ x86_order(); b(); }); }
static void on_done(id<MTLCommandBuffer> c, MTLCommandBufferHandler b) { [c addCompletedHandler:^(id<MTLCommandBuffer> done) { x86_order(); b(done); }]; }
static void on_shown(id<MTLDrawable> d, MTLDrawablePresentedHandler b) { [d addPresentedHandler:^(id<MTLDrawable> shown) { x86_order(); b(shown); }]; }
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 260000
static void on_fed(MTL4CommitOptions *o, MTL4CommitFeedbackHandler b) API_AVAILABLE(macos(26.0));
static void on_fed(MTL4CommitOptions *o, MTL4CommitFeedbackHandler b) { [o addFeedbackHandler:^(id<MTL4CommitFeedback> f) { x86_order(); b(f); }]; }
#endif
struct own_thread_args { void *(*f)(void *); void *arg; };
static void *own_thread_begins(void *p)
{
    const struct own_thread_args a = *(struct own_thread_args *)p;
    free(p);
    x86_order();
    return a.f(a.arg);
}
static int own_thread(pthread_t *t, const pthread_attr_t *attr, void *(*f)(void *), void *arg)
{
    struct own_thread_args *a = malloc(sizeof *a);
    if (!a) return ENOMEM;
    *a = (struct own_thread_args){ f, arg };
    const int r = pthread_create(t, attr, own_thread_begins, a);
    if (r) free(a);
    return r;
}
// CrossOver's ARM64 winemac has on_main_thread as an empty stub. The main thread runs AppKit's loop there too, so the
// main queue reaches it.
#define on_main(...) on_main_queue(__VA_ARGS__)
static void on_main_queue(dispatch_block_t b)
{
    if (pthread_main_np()) { x86_order(); b(); }
    else dispatch_sync(dispatch_get_main_queue(), ^{ x86_order(); b(); });
}

// Nanoseconds of the host's clock. (Not the timebase kept in a static: filled without a lock, a thread may see half.)
#define HOST_NS() clock_gettime_nsec_np(CLOCK_UPTIME_RAW)

// Wine's x86 side loads the unix side's own MXCSR before it calls an entry, so this library and Metal ran in the
// default mode. The ARM64 one leaves FPCR as the title's code has it (flush to zero, rounding): the default here, and
// the title's again after the call.
static inline uint64_t entry_begins(void)
{
    if (!order_here) order_here = 2;
    uint64_t mode;
    __asm__ volatile("mrs %0, fpcr" : "=r"(mode) : : "memory");
    if (mode) __asm__ volatile("msr fpcr, xzr" : : : "memory");
    return mode;
}
static inline void entry_ends(uint64_t mode) { if (mode) __asm__ volatile("msr fpcr, %0" : : "r"(mode) : "memory"); }
#define ENTRY_FN(f) static NTSTATUS f##_in(void *p) { const uint64_t mode = entry_begins(); const NTSTATUS r = f(p); entry_ends(mode); return r; }
#define ENTRY_AT(f) f##_in,

// The last entry, of this library alone. `op` 0: `size` bytes from `src` are shown at `target` too, in place of what
// is there; 1: fresh pages of zeros at `target` (what victory-gpu's alias.rs asks macOS itself by a system call under
// Rosetta: in an ARM64 Wine that instruction is a system call of Windows). 2: the counts above. 3 (tests): a block
// that takes a lock without having asked for the order, on a thread of its own; then the counts. 4: sysctl(2) of the `count`
// words at `mib`, `size` bytes to `target` (out: how many there were), `from_size` from `src`.
struct arm_side_args { uint64_t op, target, src, size, kr, threads, refused, unseen, mib, count, from_size; };
static uint32_t arm_side(void *p)
{
    struct arm_side_args *a = p;
    a->kr = 0;
    if (a->op == 0) {
        mach_vm_address_t at = a->target;
        vm_prot_t now = 0, most = 0;
        a->kr = (uint64_t)(uint32_t)mach_vm_remap(mach_task_self(), &at, a->size, 0, VM_FLAGS_FIXED | VM_FLAGS_OVERWRITE, mach_task_self(), a->src,
                                                  FALSE, &now, &most, VM_INHERIT_COPY);
        if (!a->kr && at != a->target) a->kr = KERN_INVALID_ADDRESS;
    } else if (a->op == 1) {
        void *at = (void *)(uintptr_t)a->target;
        a->kr = mmap(at, a->size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_FIXED | MAP_ANON, -1, 0) == at ? 0 : 1;
    } else if (a->op == 4) {
        size_t len = a->size;
        a->kr = (uint64_t)(uint32_t)sysctl((int *)(uintptr_t)a->mib, (u_int)a->count, (void *)(uintptr_t)a->target, &len,
                                           (void *)(uintptr_t)a->src, a->from_size);
        a->size = len;
    } else if (a->op == 3) {
        pthread_t t;
        static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
        extern void *order_test_thread(void *);
        if (pthread_create(&t, NULL, order_test_thread, &lock) == 0) pthread_join(t, NULL);
    }
    a->threads = atomic_load(&order_threads);
    a->refused = atomic_load(&order_refused);
    a->unseen = atomic_load(&order_unseen);
    return 0;
}
__attribute__((visibility("hidden"))) void *order_test_thread(void *p)
{
    os_unfair_lock_lock((os_unfair_lock_t)p);
    os_unfair_lock_unlock((os_unfair_lock_t)p);
    return NULL;
}
#define ORDER_ENDS() fprintf(stderr, "victory_metal: ARM64 bridge: x86 memory order: %llu threads have it by our call, %llu refused, %llu locks taken without it (both must be 0)\n", \
                             atomic_load(&order_threads), atomic_load(&order_refused), atomic_load(&order_unseen))
#else
#define on_queue(q, ...) dispatch_async(q, __VA_ARGS__)
#define on_queue_after(when, q, ...) dispatch_after(when, q, __VA_ARGS__)
#define on_done(c, ...) [c addCompletedHandler:__VA_ARGS__]
#define on_shown(d, ...) [d addPresentedHandler:__VA_ARGS__]
#define on_fed(o, ...) [o addFeedbackHandler:__VA_ARGS__]
#define own_thread(t, attr, f, arg) pthread_create(t, attr, f, arg)
#define on_main(...) macdrv->on_main_thread(__VA_ARGS__)
#define ENTRY_FN(f)
#define ENTRY_AT(f) f,
#define ORDER_ENDS() ((void)0)
#endif
OBJC
