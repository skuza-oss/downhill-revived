/* The native renderer's resolution scale as one number, a scale code (finding 287): 1 to 8 for the
   whole scales, as always, or NATIVE_SCALE_QUARTERS | q for a fractional one, q quarters (1.25x is
   5, 1.5x 6, 1.75x 7). Every surface, picture and log line carries the code; a whole scale's code
   is its number, so everything at 1x to 8x is the same as before. The Rust renderer has the same
   rules (port/render/src/native/scale.rs).

   A surface at a fractional scale starts GS pixel x at texture pixel floor((x * q + 1) / 4), the
   first one whose centre is at or past x * q / 4, where the draws put the GS pixel's edge (the
   rasteriser's rule): GS pixels are one or two texture pixels wide, never a fraction of one, so
   copies and reads keep whole pixels.
   Header-only: native_core.inc, perf_log.c and the tests (test_native_scale.c) include it. */
#ifndef NATIVE_SCALE_H
#define NATIVE_SCALE_H

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#define NATIVE_SCALE_QUARTERS 0x100u
#define NATIVE_SCALE_MAX 8u

/* The code's scale in quarters: 4 times a whole scale, q for a fractional one. */
static inline unsigned native_scale_quarters(unsigned code)
{
    return code & NATIVE_SCALE_QUARTERS ? code & 0xFFu : code * 4u;
}

/* The code for q quarters: the whole scale q / 4 when q is a multiple of 4. */
static inline unsigned native_scale_code(unsigned quarters)
{
    return quarters % 4u ? NATIVE_SCALE_QUARTERS | quarters : quarters / 4u;
}

/* GS pixels to texture pixels at the code: gs * scale for a whole scale, floor((gs * q + 1) / 4)
   else (the same for a whole scale's q). */
static inline unsigned native_scale_px(unsigned gs, unsigned code)
{
    if (!(code & NATIVE_SCALE_QUARTERS)) return gs * code;
    return (unsigned)(((uint64_t)gs * (code & 0xFFu) + 1u) / 4u);
}

/* Smallest supported raster scale covering both dimensions of the requested input.
   Only 1x to 2x has quarter steps. Compare actual scanout sizes, including rounding. */
static inline unsigned native_scale_cover(unsigned width, unsigned height, unsigned input_w, unsigned input_h)
{
    if (!width || !height || !input_w || !input_h) return 0;
    for (unsigned q = 4; q < NATIVE_SCALE_MAX * 4u; q += q < 8 ? 1 : 4) {
        unsigned code = native_scale_code(q);
        if (native_scale_px(width, code) >= input_w && native_scale_px(height, code) >= input_h) return code;
    }
    return NATIVE_SCALE_MAX;
}

/* Texture pixels to the whole GS pixels they hold: px / scale, floor(px * 4 / q) (exact for the
   sizes native_scale_px gives a multiple of 4 GS pixels, as surfaces' are). */
static inline unsigned native_scale_gs(unsigned px, unsigned code)
{
    if (!(code & NATIVE_SCALE_QUARTERS)) return code ? px / code : 0;
    return (code & 0xFFu) ? (unsigned)((uint64_t)px * 4u / (code & 0xFFu)) : 0;
}

/* DHD_SCALE's number as a code: "1" to "8" (larger whole numbers saturate at 255, above the
   caller's limit), "1.25", "1.5" and "1.75" (any spelling of those quarters: "1.50"); 0 when the
   text is not a scale of at least 1. Another fraction keeps its whole part, as atoi did ("2.5" is
   2). */
static inline unsigned native_scale_parse(const char *text)
{
    if (!text) return 0;
    char *end = NULL;
    double v = strtod(text, &end);
    if (end == text || !(v >= 1.0) || v > 1000.0) return 0;
    /* An oversized integer must never be mistaken for a tagged scale (256 would give zero). */
    if (v >= NATIVE_SCALE_QUARTERS) return NATIVE_SCALE_QUARTERS - 1u;
    double q = v * 4.0;
    unsigned whole = (unsigned)q;
    if (q - (double)whole < 1e-6 && whole >= 5u && whole <= 7u) return native_scale_code(whole);
    return (unsigned)v;
}

/* The code as players read it: "2", "1.25", "1.5", "1.75". */
static inline const char *native_scale_text(unsigned code, char text[16])
{
    unsigned q = native_scale_quarters(code);
    if (q % 4u == 0) snprintf(text, 16, "%u", q / 4u);
    else if (q % 2u == 0) snprintf(text, 16, "%u.5", q / 4u);
    else snprintf(text, 16, "%u.%u", q / 4u, q % 4u == 1 ? 25u : 75u);
    return text;
}

#endif
