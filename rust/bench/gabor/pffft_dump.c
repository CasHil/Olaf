// Prints PFFFT outputs (bit patterns) for every size and kind gbr uses.
// Build twice: plain (SIMD path) and with -DPFFFT_SIMD_DISABLE (scalar path).
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include "pffft.h"

static float next(uint32_t *s) {
    *s = *s * 1664525u + 1013904223u;
    uint32_t b = 0x3f000000u | (*s >> 9);
    float f;
    memcpy(&f, &b, 4);
    return f - 0.75f;
}

int main(void) {
    for (int complex = 0; complex < 2; complex++) {
        for (int n = complex ? 16 : 32; n <= 65536; n *= 2) {
            int floats = complex ? 2 * n : n;
            float *in = pffft_aligned_malloc(floats * 4), *out = pffft_aligned_malloc(floats * 4),
                  *back = pffft_aligned_malloc(floats * 4);
            uint32_t s = (uint32_t)n * 3u + (uint32_t)complex;
            for (int i = 0; i < floats; i++) in[i] = next(&s);
            PFFFT_Setup *p = pffft_new_setup(n, complex ? PFFFT_COMPLEX : PFFFT_REAL);
            pffft_transform_ordered(p, in, out, NULL, PFFFT_FORWARD);
            pffft_transform_ordered(p, out, back, NULL, PFFFT_BACKWARD);
            uint64_t h1 = 1469598103934665603ull, h2 = h1;
            for (int i = 0; i < floats; i++) {
                uint32_t a, b;
                memcpy(&a, out + i, 4);
                memcpy(&b, back + i, 4);
                h1 = (h1 ^ a) * 1099511628211ull;
                h2 = (h2 ^ b) * 1099511628211ull;
            }
            printf("%s %d %016llx %016llx\n", complex ? "complex" : "real", n,
                   (unsigned long long)h1, (unsigned long long)h2);
            pffft_destroy_setup(p);
            pffft_aligned_free(in); pffft_aligned_free(out); pffft_aligned_free(back);
        }
    }
    return 0;
}
