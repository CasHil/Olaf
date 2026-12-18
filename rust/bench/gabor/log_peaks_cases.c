// Prints the peaks C's olaf_log_peaks finds in generated spectra full of
// ties, plateaus, zeros and negative zeros, for widths on both sides of the
// direct/deque switch. rust/olaf/src/log_peaks.rs generates the same input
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
    static const struct { int bins, width, time; float threshold; } cfg[] = {
        {20, 3, 2, 0}, {20, 5, 4, 0.25f}, {40, 9, 6, 0.5f}, {60, 35, 4, 0.25f},
        {60, 41, 8, 0}, {33, 33, 3, 0}, {50, 13, 32, 0.25f}, {7, 1, 2, 0}, {64, 63, 5, 0.5f},
    };
    float power[64];
    for (size_t c = 0; c < sizeof cfg / sizeof cfg[0]; ++c) {
        unsigned state = 2463534242u + (unsigned)c;
        Olaf_Log_Peaks *p = olaf_log_peaks_new((size_t)cfg[c].bins, cfg[c].width, cfg[c].time, cfg[c].threshold);
        printf("config %zu\n", c);
        for (int t = 0; t < 40; ++t) {
            for (int b = 0; b < cfg[c].bins; ++b) {
                state ^= state << 13; state ^= state >> 17; state ^= state << 5;
                /* Mostly low values with some ties, plus rare loud ones. */
                unsigned r = state % 64;
                power[b] = r == 63 ? -0.0f : r < 48 ? (float)(r % 6) / 8 : (float)(r - 40);
            }
            Olaf_Spectral_Frame f = {power, (size_t)cfg[c].bins, t, t * 128};
            if (!olaf_log_peaks_feed(p, &f, print, NULL)) printf("feed failed\n");
        }
        if (!olaf_log_peaks_flush(p, print, NULL)) printf("flush failed\n");
        olaf_log_peaks_destroy(p);
    }
    return 0;
}
