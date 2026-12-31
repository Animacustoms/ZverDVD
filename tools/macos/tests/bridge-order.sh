#!/bin/sh
# The Metal bridge starts its threads and blocks through the names of tools/macos/metal-bridge-arch.sh alone, which
# give them x86 memory order in the arm64 library: a thread started past them would read what others wrote too early
# there, now and then, and nothing would say so but the count of locks taken without it.
#   sh tools/macos/tests/bridge-order.sh
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
raw='(^|[^_[:alnum:]])(pthread_create|pthread_create_suspended_np|dispatch_(async|after|apply|barrier_async|barrier_sync|group_async|group_notify|sync)_f|dispatch_async|dispatch_async_and_wait(_f)?|dispatch_barrier_async_and_wait(_f)?|dispatch_after|dispatch_apply|dispatch_barrier_async|dispatch_group_async|dispatch_group_notify|dispatch_source_set_(event|cancel|registration)_handler(_f)?|thread_create_running|atexit)[[:space:]]*\(|on_main_thread\(|add(Completed|Scheduled|Presented|Feedback|Log)Handler:|addOperation|DisplayLink|deallocator:|notifyListener:|usingBlock:|completionHandler:|timerWithTimeInterval|scheduledTimerWith|MonitorForEventsMatchingMask|detachNewThread|dispatch_get_main_queue|performSelector'
# Known, and in need of nothing: the declaration of winemac's table (the name of its member), a buffer's deallocator that
# only gives its pages back or is none, and the archive's save as the process ends, on the thread that ends it. And of the mouse
# (metal-bridge-mouse.sh): the main queue by our own name, and AppKit's own calls on the main thread, which has the order
# since that first block (`mouse_install` sets them up): it stays on a thread. And of Metal 4's command buffer
# (metal-bridge-m4.sh): the method of ours that keeps what `on_done` gives it.
known='void \(\*on_main_thread\)|deallocator:at \? \^\(void \*ptr, NSUInteger n\) \{ mach_vm_deallocate\(mach_task_self\(\), \(mach_vm_address_t\)ptr, n\); \} : nil\]|deallocator:nil\];|^[0-9]+:[[:space:]]*atexit\(save_archive_at_exit\);|on_queue\(dispatch_get_main_queue\(\), \^\{ mouse_(install|follow)\(|\[nc addObserverForName:NS[A-Za-z]+ object:nil queue:nil usingBlock:|\[NSEvent addLocalMonitorForEventsMatchingMask:mask handler:\^NSEvent \*\(NSEvent \*event\) \{ mouse_event\(event\); return event; \}\];|^[0-9]+:- \(void\)addCompletedHandler:\(MTLCommandBufferHandler\)h$'
found() { sed -e 's,//.*,,' "$1" | grep -nE "$raw" | grep -vE "$known" || true; }
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
for part in metal-bridge.sh metal-bridge-mach.sh metal-bridge-mouse.sh metal-bridge-m4.sh metal-bridge-menu.sh menu/draw.m; do
    file=$here/$part
    [ -s "$file" ] && [ -r "$file" ] || { echo "bridge-order: $file is not there to be read" >&2; exit 1; }
    left=$(found "$file")
    [ -z "$left" ] || { echo "bridge-order: $part starts past metal-bridge-arch.sh:" >&2; echo "$left" >&2; exit 1; }
    # And the check itself finds one: with a line of each kind put in.
    while IFS= read -r line; do
        { cat "$file"; echo "$line"; } > "$tmp/part.sh"
        [ -n "$(found "$tmp/part.sh")" ] || { echo "bridge-order: does not see, in $part: $line" >&2; exit 1; }
    done <<'END'
dispatch_async(q, ^{ });
dispatch_async_f(q, NULL, f);
dispatch_async_and_wait(q, ^{ });
dispatch_group_async_f(g, q, NULL, f);
pthread_create(&t, NULL, f, NULL);
pthread_create_suspended_np(&t, NULL, f, NULL);
[c addCompletedHandler:^(id<MTLCommandBuffer> d) { }];
[s addLogHandler:^(NSString *a, NSString *b, MTLLogLevel l, NSString *m) { }];
[q addOperationWithBlock:^{ }];
[d newBufferWithBytesNoCopy:p length:n options:0 deallocator:^(void *p, NSUInteger n) { g(p); }];
CADisplayLink *link = nil;
atexit(another);
macdrv->on_main_thread(^{ });
END
done
echo "bridge-order: ok"
