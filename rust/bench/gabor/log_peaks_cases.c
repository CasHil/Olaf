// Prints the peaks C's olaf_log_peaks finds in generated spectra full of
// ties, plateaus, zeros and negative zeros, and in ramps whose maxima sit at
// the window edges, for widths on both sides of the direct/deque switch. rust/olaf/src/log_peaks.rs generates the same input
// and compares with the recorded output (rust/gabor-cases/log_peaks.txt).
#include <stdio.h>
#include <string.h>
#include "olaf_log_peaks.h"
#include "olaf_spectral_frontend.h"

static bool print(void *ctx, int64_t frame, int bin, float power) {
    (void)ctx;
    unsigned bits;
    memcpy(&bits, &power, 4);
    printf("%lld %d %08x\n", (long long)frame, bin, bits);
    return true;
}

int main(void) {
    static const struct { int bins, width, time; float threshold; int ramps; } cfg[] = {
        {20, 3, 2, 0, 0}, {20, 5, 4, 0.25f, 0}, {40, 9, 6, 0.5f, 0}, {60, 35, 4, 0.25f, 0},
        {60, 41, 8, 0, 0}, {33, 33, 3, 0, 0}, {50, 13, 32, 0.25f, 0}, {7, 1, 2, 0, 0},
        {64, 63, 5, 0.5f, 0}, {80, 35, 4, 0, 1}, {120, 41, 6, 0.25f, 1}, {100, 35, 3, 0, 1},
        {64, 63, 5, 0, 1}, {40, 33, 4, 0, 1}, {40, 9, 4, 0, 1}, {200, 101, 4, 0, 1},
    };
    float power[200];
    for (size_t c = 0; c < sizeof cfg / sizeof cfg[0]; ++c) {
        unsigned state = 2463534242u + (unsigned)c;
        Olaf_Log_Peaks *p = olaf_log_peaks_new((size_t)cfg[c].bins, cfg[c].width, cfg[c].time, cfg[c].threshold);
        printf("config %zu\n", c);
        float v = 4.0f, dir = 0.125f;
        for (int t = 0; t < 40; ++t) {
            for (int b = 0; b < cfg[c].bins; ++b) {
                state ^= state << 13; state ^= state >> 17; state ^= state << 5;
                unsigned r = state % 64;
                if (cfg[c].ramps) {
                    /* Rising and falling runs of 1/8 steps, some flat. */
                    if (r < 3) dir = -dir;
                    else if (r < 5) v = (float)r;
                    else if (r == 5) dir = dir == 0 ? 0.125f : 0;
                    v += dir;
                    if (v < 0) { v = 0; dir = 0.125f; }
                    if (v > 30) { v = 30; dir = -0.125f; }
                    power[b] = v;
                } else {
                    /* Mostly low values with some ties, plus rare loud ones. */
                    power[b] = r == 63 ? -0.0f : r < 48 ? (float)(r % 6) / 8 : (float)(r - 40);
                }
            }
            Olaf_Spectral_Frame f = {power, (size_t)cfg[c].bins, t, t * 128};
            if (!olaf_log_peaks_feed(p, &f, print, NULL)) printf("feed failed\n");
        }
        if (!olaf_log_peaks_flush(p, print, NULL)) printf("flush failed\n");
        olaf_log_peaks_destroy(p);
    }
    return 0;
}
