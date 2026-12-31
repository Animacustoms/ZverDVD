#!/bin/sh
# Prints a part of the Metal bridge's source (tools/macos/metal-bridge.sh reads it in its place, behind menu/draw.m): the menu
# over the game, and what changes while the title runs without a start anew. By itself it builds nothing.
#
# After WinMac 9628ba74 (tools/macos/metal-bridge.sh, `panel` and `draw_panels`; GPL-3.0-or-later): a picture made by the
# processor once a change and drawn last over every picture presented, the made ones too, and options given between two
# presents on the thread that presents. Ours: the menu is drawn here (menu/draw.m), on a thread of its own; its HDR; the
# numbers of HDR.
cat <<'OBJC'

// The menu: what it says comes from victory-gpu (overlay_picture.rs); how it looks is menu/draw.m's. The presents ask for it
// by the size they show at. Where the picture there is of other words or another size, one is drawn beside them and is
// there a present or two later; until then the one before is shown, in the middle of its own size. Under `menu_lock`.
static os_unfair_lock menu_lock = OS_UNFAIR_LOCK_INIT;
static char *menu_says;
static u64 menu_no, menu_shown_times; // one more with every change of the words; and with every time it is taken away
static int menu_busy;                 // one is being drawn
static id<MTLTexture> menu_tex, menu_before; // (the one before it is held one change longer: Metal 4's command buffers keep nothing, and a picture of the frame generator's is on a queue of its own)
static u64 menu_tex_no;
static double menu_tex_w, menu_tex_h; // the window it was drawn for
static CGPoint menu_at;               // its upper left corner there (the small panel is low in the window)

static void menu_put(id<MTLTexture> t) // under menu_lock
{
    if (menu_before) own_replaced(menu_before);
    menu_before = menu_tex;
    menu_tex = t;
}
// The picture of `says` for a window of `w` x `h` pixels, or nil; `corner`: where it goes.
static id<MTLTexture> menu_made(const char *says, double w, double h, CGPoint *corner)
{
    double unit;
    const int small = menu_small(says);
    const CGRect at = menu_place(w, h, small, &unit);
    const NSUInteger pw = (NSUInteger)ceil(at.size.width), ph = (NSUInteger)ceil(at.size.height);
    if (!pw || !ph || pw > 8192 || ph > 8192) return nil;
    // (`menu_place` counts from the lower left corner.)
    *corner = CGPointMake(at.origin.x, floor(h - at.origin.y - at.size.height));
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef g = CGBitmapContextCreate(NULL, pw, ph, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little);
    if (space) CGColorSpaceRelease(space);
    if (!g) return nil;
    // (Its first row on top, whatever part of a pixel the height was rounded up by.)
    CGContextTranslateCTM(g, 0, (double)ph - round((small ? MENU_SMALL_H : MENU_H) * unit));
    menu_draw(g, unit, says);
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:pw height:ph mipmapped:NO];
    d.usage = MTLTextureUsageShaderRead;
    d.storageMode = MTLStorageModeShared;
    id<MTLTexture> t = [device newTextureWithDescriptor:d];
    [t replaceRegion:MTLRegionMake2D(0, 0, pw, ph) mipmapLevel:0 withBytes:CGBitmapContextGetData(g) bytesPerRow:CGBitmapContextGetBytesPerRow(g)];
    CGContextRelease(g);
    if (t) own_resident(t);
    return t;
}
static void menu_encode(id<MTLRenderCommandEncoder> e, id<MTLTexture> t, CGPoint at, double w, double h)
{
    struct fps_hud_uniform u;
    memset(&u, 0, sizeof u);
    u.rect[0] = (float)at.x; u.rect[1] = (float)at.y;
    u.rect[2] = (float)t.width; u.rect[3] = (float)t.height;
    u.inv_target[0] = (float)(1.0 / w); u.inv_target[1] = (float)(1.0 / h);
    [e setRenderPipelineState:menu_pipeline];
    [e setVertexBytes:&u length:sizeof u atIndex:0];
    [e setFragmentTexture:t atIndex:0];
    [e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
}
static void menu_draw_over(id<MTLRenderCommandEncoder> e, double w, double h)
{
    if (!menu_pipeline || !(w >= 1) || !(h >= 1)) return;
    os_unfair_lock_lock(&menu_lock);
    id<MTLTexture> t = menu_tex;
    const CGPoint at = menu_at;
    if (menu_says && !menu_busy && (menu_tex_no != menu_no || menu_tex_w != w || menu_tex_h != h)) {
        menu_busy = 1;
        char *const says = strdup(menu_says);
        const u64 no = menu_no, times = menu_shown_times;
        on_queue(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            @autoreleasepool {
                CGPoint corner = CGPointZero;
                id<MTLTexture> made = says ? menu_made(says, w, h, &corner) : nil;
                free(says);
                os_unfair_lock_lock(&menu_lock);
                menu_busy = 0;
                if (times == menu_shown_times) {
                    // (None could be made: not tried again for the same words and size.)
                    menu_put(made);
                    menu_at = corner;
                    menu_tex_no = no; menu_tex_w = w; menu_tex_h = h;
                } else if (made) own_replaced(made); // (taken away meanwhile)
                os_unfair_lock_unlock(&menu_lock);
            }
        });
    }
    os_unfair_lock_unlock(&menu_lock);
    if (t) menu_encode(e, t, at, w, h);
}

// The passes of the present with other numbers of HDR in them, made beside the presents (their shaders are compiled: too long
// for a frame) and taken by the next one. What was asked for meanwhile is made after it.
static os_unfair_lock present_next_lock = OS_UNFAIR_LOCK_INIT;
static VictoryPresentSet *present_next_set;
static u64 present_asked;
static int present_making;
static void present_again(void)
{
    if (!present_pipeline) return; // (none yet: the first ones have the numbers)
    os_unfair_lock_lock(&present_next_lock);
    present_asked++;
    const int begin = !present_making;
    present_making = 1;
    os_unfair_lock_unlock(&present_next_lock);
    if (!begin) return;
    on_queue(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        for (int more = 1; more;) {
            @autoreleasepool {
                os_unfair_lock_lock(&present_next_lock);
                const u64 of = present_asked;
                os_unfair_lock_unlock(&present_next_lock);
                VictoryPresentSet *const s = present_set_made();
                os_unfair_lock_lock(&present_next_lock);
                // (One of its passes missing: what is shown stays as it is.)
                if (s && s->plain && s->over && s->blend && s->hud && (!hdr_layer || s->hdr[1][0])) {
                    present_next_set = s;
                    atomic_store(&present_next_there, 1);
                }
                more = of != present_asked;
                if (!more) present_making = 0;
                os_unfair_lock_unlock(&present_next_lock);
            }
        }
    });
}
static void present_next(void)
{
    os_unfair_lock_lock(&present_next_lock);
    VictoryPresentSet *const s = present_next_set;
    present_next_set = nil;
    atomic_store(&present_next_there, 0);
    os_unfair_lock_unlock(&present_next_lock);
    if (!s) return;
    present_set_taken(s);
    // (The system is told the peak of the picture as it is now.)
    const float nits = fmaxf(hdr_layer_nits, hdr_paper_white()) * (float)hdr_layer_scale();
    on_main(^{ if (hdr_layer && CAEDRMetadata.available) layer.EDRMetadata = hdr_metadata(nits); });
}

// The frame generator on or off, between two presents. On, it knows no frame before the next one: what the upscaling left, the
// frame shown last and the time since it are from before it was off.
static void fg_turn(int way)
{
    if (way == fg_mode()) return;
    if (way) {
        pthread_mutex_lock(&submit_lock);
        memset(&fg_pin, 0, sizeof fg_pin);
        fg_mfx_last = -1;
        pthread_mutex_unlock(&submit_lock);
        pthread_mutex_lock(&fg_mu);
        fg_latest = fg_prevslot = -1;
        pthread_mutex_unlock(&fg_mu);
        fg_last = 0;
        fg_dt_was[0] = fg_dt_was[1] = 0.0;
        fg_glass_forget();
    }
    atomic_store(&fg_live, way);
    atomic_store(&fps_again, 1); // (it counts the pictures shown)
    fprintf(stderr, "victory_metal: framegen: %s by the menu\n", way ? way == 1 ? "on (the mix)" : way == 3 ? "on (metalfx)" : "on (mvfg)" : "off");
}

// 51 (ABI 68): the menu and what it changes, on the thread that presents, ahead of the present.
//   op 0: the menu says `text`, `bytes` of UTF-8 (menu/draw.m's lines);  op 1: there is no menu.
//   op 2: option `slot` becomes `value` (~0: as its switch says); `value` returns what it is now, `ok` whether it can be here.
//     0 the counter: 0, 1
//     1 the frame generator: 0, 1 (the way VICTORY_FRAMEGEN names, or mvfg; both need MetalFX's upscaler, whose command has the motion vectors)
//     2 SDR white and the interface on a PQ layer, in nits: 80 to 500 (VICTORY_HDR_PAPER_WHITE)
//     3 what the layer shows as bright as SDR white, in nits: 80 to 203 (VICTORY_HDR_LAYER_WHITE)
//     4 the dark parts of an HDR10 picture lifted, in hundredths: 0 to 400 (VICTORY_HDR_SHADOWS)
//   op 4: what op 2 returns, and nothing changes.
//   op 5: `text` is NAME=value: the switch as the menu's file has it, for whoever here asks for it later. Ahead of `init`,
//     whose switches the title's side has changed for itself already (the two have an environment each).
//   op 3 (tests): the words `text` over a flat grey picture of `width` x `height`, with `slot` 1 on a PQ layer; without words the
//     picture alone. Its texels (four bytes each) go to `value`.
struct menu_args { u64 op, slot, value, ok, text, bytes, width, height; };
static void menu_test(struct menu_args *a);
static NTSTATUS menu_live(void *p)
{
    struct menu_args *a = p;
    a->ok = 0;
    @autoreleasepool {
        if (a->op == 0 && a->text && a->bytes && a->bytes < 65536) {
            char *const says = malloc(a->bytes + 1);
            if (!says) return 0;
            memcpy(says, (const void *)(uintptr_t)a->text, a->bytes);
            says[a->bytes] = 0;
            if (![NSString stringWithUTF8String:says]) { free(says); return 0; } // (not UTF-8)
            os_unfair_lock_lock(&menu_lock);
            char *const was = menu_says;
            menu_says = says; menu_no++;
            os_unfair_lock_unlock(&menu_lock);
            free(was);
            atomic_store(&menu_on, 1);
            a->ok = 1;
        } else if (a->op == 1) {
            atomic_store(&menu_on, 0);
            os_unfair_lock_lock(&menu_lock);
            char *const was = menu_says;
            menu_says = NULL; menu_shown_times++;
            menu_put(nil);
            os_unfair_lock_unlock(&menu_lock);
            free(was);
            a->ok = 1;
        } else if (a->op == 2 || a->op == 4) {
            const int set = a->op == 2;
            const int as_set = a->value == ~0ull;
            const u64 v = a->value;
            if (a->slot == 0) {
                const int was = fps_overlay_enabled();
                if (set) atomic_store(&fps_live, as_set ? -1 : v != 0);
                a->value = (u64)fps_overlay_enabled();
                if (a->value && !was) atomic_store(&fps_again, 1);
                a->ok = 1;
            } else if (a->slot == 1) {
                const char *up = getenv("VICTORY_METAL_UPSCALER");
                a->ok = fg_would() == 1 || (up && !strcmp(up, "metalfx"));
                if (a->ok && set) fg_turn(as_set ? fg_env() : v ? fg_would() : 0);
                a->value = fg_on();
            } else if (a->slot >= 2 && a->slot <= 4) {
                _Atomic int *const of = a->slot == 2 ? &hdr_live_paper : a->slot == 3 ? &hdr_live_layer : &hdr_live_shadows;
                const int want = as_set ? 0 : a->slot == 4 ? (int)MIN(v, 400ull) + 1 : a->slot == 3 ? (int)MIN(MAX(v, 80ull), 203ull) : (int)MIN(MAX(v, 80ull), 500ull);
                const int changed = set && atomic_exchange(of, want) != want;
                a->ok = hdr_layer != 0;
                if (changed && hdr_layer) present_again();
                a->value = (u64)(a->slot == 2 ? lround(hdr_paper_white()) : a->slot == 3 ? lround(hdr_layer_scale() * HDR_REFERENCE_WHITE) : lround(hdr_shadows() * 100.0));
            }
        } else if (a->op == 5 && a->text && a->bytes && a->bytes < 512) {
            char said[512];
            memcpy(said, (const void *)(uintptr_t)a->text, a->bytes);
            said[a->bytes] = 0;
            char *const value = strchr(said, '=');
            if (!value || strncmp(said, "VICTORY_", 8)) return 0;
            *value = 0;
            a->ok = setenv(said, value + 1, 1) == 0;
        } else if (a->op == 3) menu_test(a);
    }
    return 0;
}
static void menu_test(struct menu_args *a)
{
    if (!a->value || !a->width || !a->height || a->width > 4096 || a->height > 4096) return;
    pthread_mutex_lock(&present_tests);
    const int layer_kept = hdr_layer;
    hdr_layer = a->slot == 1;
    VictoryPresentSet *const s = present_set_made();
    id<MTLRenderPipelineState> const menu_kept = menu_pipeline;
    menu_pipeline = s ? s->menu : nil;
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:hdr_layer ? MTLPixelFormatBGR10A2Unorm : MTLPixelFormatBGRA8Unorm
                                                                                 width:a->width height:a->height mipmapped:NO];
    d.usage = MTLTextureUsageRenderTarget;
    d.storageMode = MTLStorageModeShared;
    id<MTLTexture> target = menu_pipeline ? [device newTextureWithDescriptor:d] : nil;
    char *const says = a->text && a->bytes ? strndup((const char *)(uintptr_t)a->text, a->bytes) : NULL;
    CGPoint corner = CGPointZero;
    id<MTLTexture> menu = says ? menu_made(says, a->width, a->height, &corner) : nil;
    free(says);
    if (target && (menu || !a->text)) {
        id<MTLCommandQueue> q = [device newCommandQueue]; // (one of its own, of Metal 3: no order with the title's work)
        id<MTLCommandBuffer> c = [q commandBuffer];
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = target;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0.5, 0.5, 0.5, 1);
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> e = [c renderCommandEncoderWithDescriptor:pass];
        if (menu) menu_encode(e, menu, corner, a->width, a->height);
        [e endEncoding];
        [c commit];
        [c waitUntilCompleted];
        if (c.status == MTLCommandBufferStatusCompleted) {
            [target getBytes:(void *)(uintptr_t)a->value bytesPerRow:a->width * 4 fromRegion:MTLRegionMake2D(0, 0, a->width, a->height) mipmapLevel:0];
            a->ok = 1;
        }
    }
    if (menu) own_replaced(menu);
    menu_pipeline = menu_kept;
    hdr_layer = layer_kept;
    pthread_mutex_unlock(&present_tests);
}
OBJC
