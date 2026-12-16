/* The Rust renderer's C glue shared by x64 (gpu_rust.c, gpu_rust_native.inc) and the browser
   (port/web/gpu_rust_web.c, gpu_rust_web_native.inc): the device ops that are one dhdr_exact_*
   call each, op_clip, Native's members (with native_core.inc and native_snapshot.inc), and the
   native backend functions both sides have alike.

   Included by each side's native .inc, after NativeExact (the provider, Rust or Web: an Exact, then
   DhdrExact *x; members native, clip_on, clip[4]) and NATIVE_GPU_SIDE, its own Native members if
   any (in the browser also NATIVE_INLINE and the gs_native_* renames). The side then defines what
   differs: op_read and native_read_wait (the browser suspends), op_clock, op_draw_skipped,
   native_replacement_view (texture packs), native_window_height and NATIVE_WINDOW (the window or
   the canvas), native_present (the window and pacing, or the canvas at web_present) and
   native_init. */

#include "dhd_render_ext.h"       /* dhdr_native_picture_indexed, dhdr_device_max_texture (-Iport/render/include) */

/* DHD_SCALE up to 8 (finding 086, S1). native_wanted caps a surface at NATIVE_SURFACE_MAX GS
   pixels a side, so 8x needs 16384-texel textures: Direct3D 12 guarantees that size
   (D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION), desktop Vulkan drivers give 16384 or 32768, and the
   browser's device asks for its adapter's largest (WebGPU guarantees 8192). native_scale_hold
   lowers the scale to what the device takes. A size it refuses anyway fails in dhdr_native_surface
   with a log line, keeping the old texture. */
#define NATIVE_SURFACE_MAX 2048u
/* NATIVE_PHONE_SCALE_MAX, the phones' limit (6x), shared with the phone launchers */
#include "../render/include/dhd_limits.h"
/* What holds a device's scale limit below NATIVE_SCALE_MAX (Native scale_reason). */
enum { NATIVE_SCALE_FREE, NATIVE_SCALE_MEMORY, NATIVE_SCALE_TEXTURE, NATIVE_SCALE_PHONE };

#ifndef NATIVE_GPU_SIDE
#define NATIVE_GPU_SIDE
#endif

typedef DhdrTexture *NativeView;   /* a replacement: a texture pack's or the sharp font's */
/* A decoded texture: its Rust texture (gpu; native_core.inc asks for it as texture) and its sharp
   font, or NULL. */
#define NATIVE_TEXTURE_GPU union { DhdrTexture *gpu; DhdrTexture *texture; }; DhdrTexture *sharp;
/* A surface's texture lives in Rust under the surface's index; native_core.inc only asks whether
   it exists (texture, srv: 1 once dhdr_native_surface made it). */
#define NATIVE_SURFACE_GPU unsigned texture, srv;
#define NATIVE_GPU \
    DhdrNative *r;                     /* the Rust renderer (x64: render thread, under context_lock) */ \
    ReplaceDevice replace;             /* replacements over dhdr_replace_create */ \
    struct NativeSnapshot *snapshot;   /* the picture handed to dhdr_native_picture */ \
    int dual;                          /* asked for dual-source blending */ \
    int present_failed;                /* dhdr_native_present failed: no more presents */ \
    unsigned scale_limit;              /* the largest scale this device takes (native_scale_hold) */ \
    unsigned scale_asked;              /* DHD_SCALE before that limit (0: the window's match) */ \
    unsigned scale_dlss;               /* automatic request before the device limit, 0 for DHD_SCALE */ \
    int scale_reason;                  /* NATIVE_SCALE_*: what holds the limit below NATIVE_SCALE_MAX */ \
    uint64_t scale_memory;             /* the memory native_scale_hold counted (bytes; 0: unknown) */ \
    NATIVE_GPU_SIDE

#include "native_core.inc"

#include "native_snapshot.inc"   /* NativeSnapshot, native_snapshot: Native's field as a DhdrPicture */

/* ---- the device ops (gpu_exact.inc's op_* seam): one dhdr_exact_* call each ---- */

static void op_write(Exact *gpu, int buffer, uint32_t offset, const void *data, uint32_t bytes)
{
    dhdr_exact_write(((NativeExact *)gpu)->x, (uint32_t)buffer, offset, data, bytes);
}

static void op_copy(Exact *gpu, int from, uint32_t from_offset, int to, uint32_t to_offset, uint32_t bytes)
{
    dhdr_exact_copy(((NativeExact *)gpu)->x, (uint32_t)from, from_offset, (uint32_t)to, to_offset, bytes);
}

static void op_batch(Exact *gpu, uint32_t offset, uint32_t x, uint32_t y)
{
    dhdr_exact_batch(((NativeExact *)gpu)->x, offset, x, y);
}

/* P_COPY, or P_SCANOUT with the picture's size in the high halves: Rust sizes the display texture
   and logs a failure itself (the record is then dropped, and the capture finds no picture), so
   this always reports 1. */
static int op_record(Exact *gpu, int pipeline, uint32_t x, uint32_t y)
{
    dhdr_exact_record(((NativeExact *)gpu)->x, (uint32_t)pipeline, x, y);
    return 1;
}

static void op_submit(Exact *gpu)
{
    dhdr_exact_submit(((NativeExact *)gpu)->x);
}

/* The native renderer's probe window (native_core.inc sets it; never on without DHD_RENDER=native). */
static int op_clip(const Exact *gpu, int box[4])
{
    const NativeExact *p = (const NativeExact *)gpu;
    if (!p->clip_on) return 0;
    memcpy(box, p->clip, sizeof p->clip);
    return 1;
}

/* ---- replacement textures (replace_texture.h; x64: loader threads and the GS worker) ---- */

static void *native_replace_create(void *context, const uint8_t *pixels, unsigned w, unsigned h, unsigned levels)
{
    (void)context;
    return dhdr_replace_create(pixels, w, h, levels);
}
static void native_replace_retain(void *view) { dhdr_texture_retain(view); }
static void native_replace_release(void *view) { dhdr_texture_release(view); }

/* ---- decoded textures (GS worker; dhdr_texture_* run on any thread) ---- */

static uint8_t *native_pack_image(void *entry, unsigned *w, unsigned *h) { return texpack_image(entry, w, h); }

static int native_texture_create(Native *n, NativeTexture *t, const uint32_t *pixels, unsigned w, unsigned h,
                                 int sharp, uint64_t key, TexPackEntry *pack)
{
    if (!(t->gpu = dhdr_texture_create(pixels, w, h))) return 0;
    FontSharpPack replaced = {native_pack_image, pack};
    if (sharp) t->sharp = font_sharp_view(&n->replace, pixels, w, h, key, pack ? &replaced : NULL);
    return 1;
}

static void native_texture_release(NativeTexture *t)
{
    dhdr_texture_release(t->gpu);
    dhdr_texture_release(t->sharp);
    t->gpu = NULL; t->sharp = NULL;
}


/* ---- the picture (x64: render thread, context lock held) ---- */

/* The surface's texture at its scale and at least want[] GS pixels, keeping what it holds (Rust
   grows it and copies the old contents in; new texels are zero). On failure the old texture, if
   any, stays. */
static int native_surface_resources(Native *n, NativeSurface *s, const unsigned want[2])
{
    unsigned scale = native_surface_scale(n, s);
    unsigned w = native_scale_px(want[0], scale), h = native_scale_px(want[1], scale);
    /* Rust also needs a changed scale when the existing texture is large enough. */
    if (s->texture && s->scale == scale && s->size[0] >= w && s->size[1] >= h) return 1;
    s->scale = scale;
    uint32_t size[2] = {0, 0};
    if (!dhdr_native_surface(n->r, (uint32_t)(s - n->surfaces), s->scale, w, h, s->depth, size)) return s->texture != 0;
    s->size[0] = size[0]; s->size[1] = size[1];
    s->texture = s->srv = 1;
    return 1;
}

/* The height the picture is shown at: the window's (x64) or the canvas's (browser). Per side. */
static unsigned native_window_height(Native *n);

/* DHD_SCALE=window: the smallest scale whose picture is as tall as the window, up to the limit;
   *wanted that scale without the limit, words the window's and the picture's heights. */
static unsigned native_match_window(Native *n, const NativeFrame *f, unsigned *wanted, char *words, size_t size)
{
    unsigned height = native_window_height(n);
    unsigned lines = f->display_surface >= 0 && f->display[6] ? f->display[6] : 448, scale = 1;
    while (scale < NATIVE_SCALE_MAX && scale * lines < height) scale++;
    *wanted = scale;
    snprintf(words, size, " (%u lines, picture %u)", height, lines);
    return scale < n->scale_limit ? scale : n->scale_limit;
}

#define NATIVE_SCALED_BYTES (16ull << 20)   /* native_scale_hold's */

/* The scale the pictures are drawn at ([0]) and the one asked for ([1]: DHD_SCALE's, or the window's
   match before the limit), from the first picture on (0 before), for the PC SETTINGS page (x64:
   host_service_gs_scale). Scale codes (native_scale.h): 1.5x is NATIVE_SCALE_QUARTERS | 6. Written
   by the render thread, read by the game's. */
static volatile unsigned native_scale_now[2];

/* dhd.log's line for the scale the pictures are drawn at, once native_picture knows it: the scale,
   ", capped" when it is less than the one asked for (wanted), what was asked (DHD_SCALE's number or
   the window's match, or DLSS), what this device allows and why. Logged when the request changes.
   The launcher reads it from the last run's dhd.log to say what the GPU
   allows (port/launcher/src-tauri/src/scale.rs): keep its words. */
static void native_scale_report(Native *n, unsigned wanted, const char *window)
{
    char asked[64], why[192] = "", text[16], used[16];
    if (n->scale_dlss) snprintf(asked, sizeof asked, "DLSS%s", window);
    else if (n->scale_asked) snprintf(asked, sizeof asked, "%sx asked", native_scale_text(n->scale_asked, text));
    else snprintf(asked, sizeof asked, "%s asked%s", NATIVE_WINDOW, window);
    if (n->scale_reason == NATIVE_SCALE_MEMORY) {
        /* (the limit is whole, at least 4: a fractional scale is never over it) */
        unsigned over = native_scale_quarters(wanted) > n->scale_limit * 4u ? wanted : n->scale_limit + 1;
        snprintf(why, sizeof why, " (graphics memory: %ux needs %llu MiB, over the %llu MiB budget, half of the %llu MiB the GPU has)",
                 over, (unsigned long long)((uint64_t)over * over * NATIVE_SCALED_BYTES >> 20),
                 (unsigned long long)(n->scale_memory >> 21), (unsigned long long)(n->scale_memory >> 20));
    } else if (n->scale_reason == NATIVE_SCALE_TEXTURE)
        snprintf(why, sizeof why, " (largest texture: %u pixels a side)", (unsigned)dhdr_device_max_texture());
    else if (n->scale_reason == NATIVE_SCALE_PHONE)
        snprintf(why, sizeof why, " (phones: up to %ux)", NATIVE_PHONE_SCALE_MAX);
    fprintf(stderr, "gs native: resolution scale %sx%s: %s, this GPU allows up to %ux%s\n",
            native_scale_text(n->scale, used),
            native_scale_quarters(n->scale) < native_scale_quarters(wanted) ? ", capped" : "", asked, n->scale_limit, why);
}

#if defined(_WIN32) && !defined(DHD_GS_TEST_BUILD)
extern uint32_t dhd_dlss_render_size(uint32_t output_width, uint32_t output_height, uint32_t axis);

/* The device is installed in gs_gpu_init, but the window arrives later in gs_gpu_surface.
   Query the fitted game picture here, before its frame and Z buffers are prepared. Movies,
   blank fields and a minimised window have no new game viewport to size against. */
static unsigned native_dlss_scale(Native *n, const NativeFrame *f, char *words, size_t size)
{
    if (!dhd_dlss_active()) return 0;
    if (f->movie_on || f->display_surface < 0 || !f->display[5] || !f->display[6]) return n->scale_dlss;
    unsigned w, h;
    window_size(&n->exact->window, &w, &h);
    if (!w || !h) return n->scale_dlss;
    float vw, vh;
    native_viewport(n, f, w, h, &vw, &vh);
    unsigned out_w = (unsigned)vw, out_h = (unsigned)vh;
    /* Rust reconstructs native_present_rect's full extent before the split-screen crop. */
    int view = gs_native_view;
    if (view >= 1 && view <= 4) out_w *= 2, out_h *= 2;
    if (out_w > 8192 || out_h > 8192) return 0;  /* dlss::reconstruct's output limit */
    unsigned input_w = dhd_dlss_render_size(out_w, out_h, 0);
    unsigned input_h = dhd_dlss_render_size(out_w, out_h, 1);
    unsigned wanted = native_scale_cover(f->display[5], f->display[6], input_w, input_h);
    if (wanted && wanted != n->scale_dlss)
        snprintf(words, size, " (input %ux%u, output %ux%u)", input_w, input_h, out_w, out_h);
    return wanted;
}
#endif

static void native_select_scale(Native *n, const NativeFrame *f)
{
    char window[48] = "";
    unsigned dlss = 0;
#if defined(_WIN32) && !defined(DHD_GS_TEST_BUILD)
    dlss = native_dlss_scale(n, f, window, sizeof window);
#endif
    if (n->scale && dlss == n->scale_dlss) return;
    unsigned wanted = dlss ? dlss : n->scale_asked;
    unsigned scale = dlss ? dlss : n->scale_setting;
    if (!scale) scale = native_match_window(n, f, &wanted, window, sizeof window);
    if (native_scale_quarters(scale) > n->scale_limit * 4u) scale = n->scale_limit;
    n->scale_dlss = dlss;
    n->scale = scale;
    native_scale_report(n, wanted, window);
    native_scale_now[1] = wanted;
    native_scale_now[0] = scale;
}

/* One picture: the field's commands (with these vertices) drawn and scanned out, then
   native_present (x64: presented at once; the browser: shown by the web_present that follows). */
static void native_picture(Native *n, NativeFrame *f, const NativeVertex *vertices, float t)
{
    static int spikes = -1;
    if (spikes < 0) spikes = getenv("DHD_SPIKES") != NULL;
    double start = n->trace_pictures || spikes ? host_wall_seconds() : 0;
#ifdef DHD_IOS_RENDER
    /* the picture's shape as the game had it at this field (iOS's live aspect, widescreen.c) */
    n->wide = f->output_aspect > 0 ? (float)f->output_aspect : 0;
    n->aspect = f->output_aspect < 0 ? 0 : n->wide ? n->wide : 4.0f / 3;
#endif
    native_select_scale(n, f);
    double rs = native_rstat_start();
    native_prepare_surfaces(n, f);
    double prepared = spikes ? host_wall_seconds() : 0;
    native_rstat_add(RSTAT_PREPARE, rs);
    rs = native_rstat_start();
    const DhdrPicture *picture = native_snapshot(n->snapshot, n, f, vertices);
    double snapped = spikes ? host_wall_seconds() : 0;
    native_rstat_add(RSTAT_SNAPSHOT, rs);
    rs = native_rstat_start();
    DhdrPictureResult r;
    memset(&r, 0, sizeof r);
    int shown = 0;
#ifdef NATIVE_DLSS_CAMERA
    /* Only a supported viewport has a DLSS scale. Never shift geometry
       if native depth can reach the game, including during startup. */
    if (n->scale_dlss && n->exact_probe == 1) dhd_dlss_camera_submit(f->field, &f->camera);
#endif
    /* An indexed field's draws are ranges of its indices (native_core.inc's Native indexed). */
    int drawn = n->indexed ? dhdr_native_picture_indexed(n->r, picture, f->indices, f->index_count, &r)
                           : dhdr_native_picture(n->r, picture, &r);
    if (drawn) {
        n->display_width = r.display_width; n->display_height = r.display_height;
        shown = r.shown != 0;
    }
    /* Native VU (finding 194): a GPU that can't draw the translated meshes (the renderer logged why)
       sends every batch back to the VU from its next run, for the rest of the session */
    if (__atomic_load_n(&gs_mesh_mode, __ATOMIC_RELAXED) && !dhdr_native_meshes())
        __atomic_store_n(&gs_mesh_mode, 0, __ATOMIC_RELAXED);
    native_note_flat(n, f);
    double encoded = spikes ? host_wall_seconds() : 0;
    native_rstat_add(RSTAT_DRAW, rs);
    if (n->trace_pictures) {   /* no GPU timestamps on WebGPU yet: gpu_ms -1 */
        fprintf(n->trace_pictures, "%llu,%.3f,%.3f,%.3f,%llu,%llu,%llu,%llu,%llu,%llu,%llu\n",
                (unsigned long long)f->field, t, (host_wall_seconds() - start) * 1000, -1.0,
                (unsigned long long)r.draws, (unsigned long long)r.self_copies, (unsigned long long)r.self_copy_px,
                (unsigned long long)r.copies, (unsigned long long)r.copy_px, (unsigned long long)r.imports,
                (unsigned long long)r.import_px);
    }
    if (shown) {
        n->movie_rows = f->movie_on ? f->movie_rows : 0;   /* native_present_rect's shape */
        native_present(n);
    }
    if (spikes) {   /* the render thread's picture by part: surfaces, snapshot, draw, present */
        double end = host_wall_seconds();
        if (end - start >= 0.004)
            fprintf(stderr, "spike_render: field=%llu start=%.9f ms=%.3f prepare_ms=%.3f snapshot_ms=%.3f draw_ms=%.3f present_ms=%.3f\n",
                    (unsigned long long)f->field, start, (end - start) * 1e3, (prepared - start) * 1e3,
                    (snapped - prepared) * 1e3, (encoded - snapped) * 1e3, (end - encoded) * 1e3);
    }
}

/* A present failed: per side, a lost device is noticed (x64: the game ends, finding 171). */
static void native_device_lost(void);

/* The displayed picture onto surface, configured to w x h (the window or the canvas): drawn in the
   rectangle that keeps its shape (native_present_rect), the sides filled for widescreen's 4:3
   pictures, resize when the size changed.
   dhdr_native_present's answer: 1 drawn (the caller presents it), 0 skipped (no picture yet,
   timeout), -1 failed (then present_failed: no more presents). */
static int native_present_draw(Native *n, DhdrSurface *surface, unsigned w, unsigned h, int resize)
{
    DhdrPresentRect r;
    memset(&r, 0, sizeof r);
    NativeRect cut;
    r.fill = (uint32_t)native_present_rect(n, w, h, r.rect, &cut);
    r.cut[0] = cut.left < 0 ? 0 : cut.left;
    r.cut[1] = cut.top < 0 ? 0 : cut.top;
    r.cut[2] = cut.right > (int)w ? (int)w : cut.right;
    r.cut[3] = cut.bottom > (int)h ? (int)h : cut.bottom;
    r.window_w = w; r.window_h = h;
    r.resize = resize;
    int drawn = dhdr_native_present(n->r, surface, &r);
    if (drawn < 0) {
        n->present_failed = 1;
        fprintf(stderr, "gs native: presenting failed; no more pictures are shown\n");
        native_device_lost();
    }
    return drawn;
}

/* The wait between dhdr_native_read_begin and _finish. Per side (x64: none, the finish blocks; the
   browser suspends in web_gpu_await). 1 = mapped. */
static int native_read_wait(void);

/* The displayed picture (display_width x display_height) into pixels; 0 when there is none. */
static int native_read_display(Native *n, uint32_t *pixels)
{
    uint32_t w = 0, h = 0;
    if (!n->display_width || !dhdr_native_read_begin(n->r, &w, &h)) return 0;
    int mapped = native_read_wait();
    if (w == n->display_width && h == n->display_height) return dhdr_native_read_finish(n->r, pixels) && mapped;
    /* Not the picture native_picture last reported: finish the read elsewhere, report none. */
    uint32_t *other = malloc((size_t)w * h * 4);
    if (!other) native_oom("display read");
    dhdr_native_read_finish(n->r, other);
    free(other);
    fprintf(stderr, "gs native: display read %ux%u, expected %ux%u\n", w, h, n->display_width, n->display_height);
    return 0;
}

/* A colour surface's GS pixels (finding 250), the same begin, wait and finish as the display's. */
static int native_read_surface(Native *n, int index, const uint32_t rect[4], uint32_t *pixels, uint32_t size[2])
{
    if (index < 0 || !dhdr_native_surface_read_begin(n->r, (uint32_t)index, rect, size)) return 0;
    int mapped = native_read_wait();
    return dhdr_native_surface_read_finish(n->r, pixels) && mapped;
}

/* DHD_PRESENT_FILTER=point keeps the picture's pixels sharp; linear by default. Then DHD_ASPECT. */
static void native_present_options(Native *n)
{
    const char *present_filter = getenv("DHD_PRESENT_FILTER");
    dhdr_native_options(n->r, present_filter && !strcmp(present_filter, "point") ? DHDR_NATIVE_POINT_FILTER : 0);
    native_aspect_options(n);
}

/* ---- creation ---- */

/* The largest scale this device takes (n->scale_limit, and why: n->scale_reason), and DHD_SCALE
   held to it (n->scale_asked keeps the setting): every surface (up to NATIVE_SURFACE_MAX GS pixels
   a side) fits in the device's largest texture (dhdr_device_max_texture), and the upscaled ones
   (the frame and Z buffers, about NATIVE_SCALED_BYTES at 1x, growing with the scale squared) in at
   most half of memory, the dedicated graphics memory (x64: DXGI's DedicatedVideoMemory, as the
   texture pack's budget; 0 when unknown, as in the browser). Memory never takes it below 4, as
   before. native_scale_report says it all in dhd.log at the first picture. */
static void native_scale_hold(Native *n, uint64_t memory)
{
    unsigned limit = NATIVE_SCALE_MAX, texture = dhdr_device_max_texture() / NATIVE_SURFACE_MAX;
    n->scale_reason = NATIVE_SCALE_FREE;
    if (texture && texture < limit) limit = texture, n->scale_reason = NATIVE_SCALE_TEXTURE;
#if defined(__ANDROID__) || defined(DHD_IOS_RENDER)
    if (limit > NATIVE_PHONE_SCALE_MAX) limit = NATIVE_PHONE_SCALE_MAX, n->scale_reason = NATIVE_SCALE_PHONE;
#endif
    while (memory && limit > 4 && (uint64_t)limit * limit * NATIVE_SCALED_BYTES > memory / 2)
        limit--, n->scale_reason = NATIVE_SCALE_MEMORY;
    n->scale_limit = limit;
    n->scale_memory = memory;
    n->scale_asked = n->scale_setting;
    if (native_scale_quarters(n->scale_setting) > limit * 4u) n->scale_setting = limit;
}

/* native_init's common half: the Native over exact, dual-source blending when the device has it
   (the device decided: DHD_WGPU_DUAL_SOURCE, Intel GPUs; finding 188), the Rust native renderer, the present options, the scale limit (native_scale_hold
   with memory) and the replacements' device. NULL when unavailable (g keeps the exact renderer);
   *start: the time before Rust built its shaders and pipelines. */
static Native *native_create_rust(NativeExact *exact, uint64_t memory, double *start)
{
    Native *n = native_create(exact);
    if (!n) return NULL;
    /* n->color_pixel: the page word -> pixel map native_write_high places alpha-upload bits with
       (without it every bit lands on pixel 0). Rust builds its own copy of the table for
       native_convert (init.rs inverse_table); C needs only color_pixel from it. */
    static uint32_t inverse[4096];
    native_inverse_table(n, inverse);
    n->dual = (dhdr_device_features() & DHDR_FEAT_DUAL_SOURCE) != 0;
    *start = host_wall_seconds();
    if (!(n->r = dhdr_native_create(n->dual ? DHDR_NATIVE_DUAL : 0)) ||
        !(n->snapshot = calloc(1, sizeof *n->snapshot))) {
        fprintf(stderr, "gs native: WebGPU objects unavailable on this device\n");
        dhdr_native_destroy(n->r);
        return NULL;   /* leaks the shared state: once, at start-up */
    }
    native_present_options(n);
    native_scale_hold(n, memory);
    /* Replacements (x64: a texture pack and the sharp font; the browser: the sharp font): Rust
       samples them with mipmaps, anisotropic when the GS filters, point magnification when it
       doesn't, with clamped or repeating coordinates as the GS has them. */
    n->replace_on = 1;
    n->replace.create = native_replace_create; n->replace.retain = native_replace_retain;
    n->replace.release = native_replace_release; n->replace.context = n;
    return n;
}
