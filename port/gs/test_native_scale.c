/* Scale codes (port/gs/native_scale.h, finding 287): DHD_SCALE's numbers, whole and fractional, the
   texture pixels a GS pixel starts at, the GS pixels a texture holds and the words dhd.log prints.
   Whole scales must keep the integer arithmetic they always had. The Rust half has the same rules
   (port/render/src/native/scale.rs, its tests). GPL-3.0-or-later. */
#include "native_scale.h"

#include <stdio.h>
#include <string.h>

static int failures;
#define CHECK(c) do { if (!(c)) { fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); failures++; } } while (0)

int main(void)
{
    const unsigned q125 = NATIVE_SCALE_QUARTERS | 5, q15 = NATIVE_SCALE_QUARTERS | 6, q175 = NATIVE_SCALE_QUARTERS | 7;
    char text[16];

    /* DHD_SCALE's text */
    CHECK(native_scale_parse("1") == 1 && native_scale_parse("8") == 8 && native_scale_parse("12") == 12);
    CHECK(native_scale_parse("1.25") == q125 && native_scale_parse("1.5") == q15 && native_scale_parse("1.50") == q15);
    CHECK(native_scale_parse("1.75") == q175);
    CHECK(native_scale_parse("2.0") == 2 && native_scale_parse("1.0") == 1);
    CHECK(native_scale_parse("2.5") == 2 && native_scale_parse("1.3") == 1);   /* as atoi took them */
    CHECK(native_scale_parse("0") == 0 && native_scale_parse("0.75") == 0 && native_scale_parse("") == 0);
    CHECK(native_scale_parse("window") == 0 && native_scale_parse(NULL) == 0 && native_scale_parse("-2") == 0);
    for (unsigned value = 256; value <= 1000; value++) {
        snprintf(text, sizeof text, "%u", value);
        unsigned code = native_scale_parse(text);
        CHECK(!(code & NATIVE_SCALE_QUARTERS) && native_scale_quarters(code) > 8 * 4);
    }

    /* whole scales: the arithmetic before */
    for (unsigned s = 1; s <= 8; s++) {
        CHECK(native_scale_quarters(s) == 4 * s && native_scale_code(4 * s) == s);
        for (unsigned x = 0; x <= 2048; x += 7) CHECK(native_scale_px(x, s) == x * s);
        for (unsigned p = 0; p <= 16384; p += 13) CHECK(native_scale_gs(p, s) == p / s);
    }

    /* fractional: GS pixel x starts at the first texture pixel whose centre is past x * q / 4 */
    const unsigned codes[3] = {q125, q15, q175};
    for (unsigned k = 0; k < 3; k++) {
        unsigned c = codes[k], q = c & 0xFF;
        CHECK(native_scale_code(q) == c);
        for (unsigned x = 0; x < 2048; x++) {
            unsigned start = native_scale_px(x, c), next = native_scale_px(x + 1, c);
            CHECK(next - start == 1 || next - start == 2);
            for (unsigned p = start; p < next; p++) CHECK((unsigned)((p + 0.5) * 4 / q) == x);
        }
        for (unsigned want = 64; want <= 2048; want += 64) CHECK(native_scale_gs(native_scale_px(want, c), c) == want);
    }
    CHECK(native_scale_px(640, q15) == 960 && native_scale_px(448, q15) == 672);
    CHECK(native_scale_px(640, q125) == 800 && native_scale_px(640, q175) == 1120);

    /* DLSS inputs at 1920x1080: DLAA, Quality, Balanced, Performance, Ultra Performance. */
    CHECK(native_scale_cover(640, 448, 1920, 1080) == 3);
    CHECK(native_scale_cover(640, 448, 1280, 720) == 2);
    CHECK(native_scale_cover(640, 448, 1114, 626) == q175);
    CHECK(native_scale_cover(640, 448, 960, 540) == q15);
    CHECK(native_scale_cover(640, 448, 640, 360) == 1);
    CHECK(native_scale_cover(640, 448, 800, 560) == q125);
    CHECK(native_scale_cover(640, 448, 800, 561) == q15);
    CHECK(native_scale_cover(640, 448, 1281, 720) == 3);
    CHECK(native_scale_cover(640, 448, 7680, 4320) == NATIVE_SCALE_MAX);
    CHECK(native_scale_cover(640, 448, 0, 720) == 0 && native_scale_cover(640, 448, 1280, 0) == 0);
    CHECK(native_scale_cover(0, 448, 800, 560) == 0 && native_scale_cover(640, 0, 800, 560) == 0);
    CHECK(native_scale_cover(641, 449, 801, 561) == q125);
    CHECK(native_scale_cover(641, 449, 802, 561) == q15);

    /* the words */
    CHECK(!strcmp(native_scale_text(2, text), "2") && !strcmp(native_scale_text(q125, text), "1.25"));
    CHECK(!strcmp(native_scale_text(q15, text), "1.5") && !strcmp(native_scale_text(q175, text), "1.75"));
    CHECK(!strcmp(native_scale_text(0, text), "0"));

    if (failures) return 1;
    puts("native scale: DHD_SCALE 1-8 and 1.25/1.5/1.75 parsed; whole scales keep their arithmetic; "
         "fractional GS pixels are 1 or 2 texels, by the rasteriser's rule");
    return 0;
}
