// SPDX-License-Identifier: AGPL-3.0-or-later
// Randomized gbr analyzer cases: rust/olaf/src/gbr/analyze/cases.rs runs the
// same generator and compares a hash of each case's output. Unlike the grid,
// these call the analyzer directly: unaligned and negative start times,
// several analyses into one coefficient set, the lowpass band and reads
// outside the analyzed range.
#include "gbr_analyze.h"
#include "gbr_analyzer.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint32_t rng;
static uint32_t next(void) {
    rng ^= rng << 13;
    rng ^= rng >> 17;
    rng ^= rng << 5;
    return rng;
}
static uint32_t below(uint32_t n) { return next() % n; }

static uint64_t fnv(uint64_t h, uint64_t v) {
    for (int i = 0; i < 8; i++) h = (h ^ ((v >> (8 * i)) & 255)) * 0x100000001b3ULL;
    return h;
}

static unsigned long long bits(double d) {
    uint64_t u;
    memcpy(&u, &d, 8);
    return (unsigned long long)u;
}

static const double bands[] = {1.0, 2.0, 3.0, 6.0, 7.5, 12.0, 17.0, 24.0, 48.0};
static const double refs[] = {0.25, 0.125, 0.5, 0.0275, 0.0625};

int main(int argc, char **argv) {
    int cases = argc > 1 ? atoi(argv[1]) : 60;
    float *s = malloc(sizeof(float) * 40000);
    float *mags = malloc(sizeof(float) * 200000);
    for (int c = 0; c < cases; c++) {
        rng = 0x85ebca6bu ^ (uint32_t)(c * 104729 + 7);
        double bpo = bands[below(9)];
        uint32_t lo = below(8);
        double ff_min = lo == 0 ? 0.49 : lo == 1 ? 0.25 : (double)(1 + below(300)) / 2000.0;
        uint32_t rk = below(7);
        double ff_ref = rk < 5 ? refs[rk] : rk == 5 ? ff_min : (double)(1 + below(1000)) / 2000.0;
        printf("case %d bpo %llx ffmin %llx ffref %llx\n", c, bits(bpo), bits(ff_min), bits(ff_ref));
        Gbr_Log_Fq_Scale scale;
        if (!gbr_log_fq_scale_init(&scale, bpo, ff_min, ff_ref)) {
            printf("invalid scale\n");
            continue;
        }
        Gbr_Parameters params;
        gbr_parameters_init(&params);
        Gbr_Analyzer *a = gbr_analyzer_new(&params, &scale);
        if (!a) {
            printf("invalid analyzer\n");
            continue;
        }
        printf("bands %d %d octaves %d\n", a->n_bandpass_bands_total, a->n_bands_total, a->n_octaves);
        for (int o = 0; o < a->n_octaves; o++)
            printf("%u %d ", gbr_analyzer_fat_size(a, o), gbr_analyzer_align(a, o));
        printf("\n");
        Gbr_Coefs *coefs = gbr_coefs_new(a);
        int64_t tmin = 0, tmax = 0;
        int any = 0;
        int calls = 1 + (int)below(3);
        for (int k = 0; k < calls; k++) {
            uint32_t tk = below(10);
            int64_t t0 = tk == 0 ? 0 : tk == 1 ? -(int64_t)below(4) * 4096
                       : (int64_t)below(100000) - 50000;
            uint32_t lk = below(10);
            int64_t len = lk == 0 ? 0 : lk == 1 ? -1 - (int64_t)below(5)
                        : lk == 2 ? 1 + (int64_t)below(64)
                        : lk == 3 ? ((int64_t)1 << (8 + below(8))) - 2 * (int64_t)gbr_analyzer_fat_size(a, 0)
                        : 1 + (int64_t)below(40000);
            /* lk == 3: a length that exactly fills an FFT plan with its padding. */
            if (lk == 3 && len < 1) len = 1;
            if (below(20) == 0) t0 = INT64_MIN + (int64_t)below(4);
            if (t0 < -100000 && len < 0) len = -len;
            if (below(20) == 0) {
                len = 1 + (int64_t)below(64);
                t0 = INT64_MAX - len - (int64_t)below(4);
            }
            int64_t n = len > 0 ? len : 0;
            for (int64_t i = 0; i < n; i++) {
                uint32_t r = below(8);
                s[i] = r == 0 ? 0.0f : (float)((int)below(65536) - 32768) / 32768.0f;
            }
            int ok = gbr_analyzer_analyze(a, s, t0, t0 + len, coefs);
            printf("analyze %lld %lld %d\n", (long long)t0, (long long)len, ok);
            if (ok && len > 0 && t0 > -100000 && t0 < 100000) {
                if (!any || t0 < tmin) tmin = t0;
                if (!any || t0 + len > tmax) tmax = t0 + len;
                any = 1;
            }
        }
        uint64_t h = 0xcbf29ce484222325ULL;
        for (int b = 0; b < a->n_bands_total; b++) {
            int step = gbr_analyzer_band_step_log2(a, b);
            int64_t i0 = any ? (tmin >> step) - 70 : -10;
            int64_t i1 = any ? (tmax >> step) + 70 : 10;
            gbr_coefs_band_magnitudes(coefs, b, i0, i1, mags);
            uint64_t m = 0xcbf29ce484222325ULL;
            int64_t nz = 0;
            for (int64_t i = 0; i < i1 - i0; i++) {
                uint32_t v;
                memcpy(&v, &mags[i], 4);
                m = fnv(m, v);
                nz += v != 0;
            }
            printf("b %d %d %lld %lld %lld %016llx\n", b, step, (long long)i0, (long long)i1,
                   (long long)nz, (unsigned long long)m);
            h = fnv(h, m);
        }
        printf("end %016llx\n", (unsigned long long)h);
        gbr_coefs_destroy(coefs);
        gbr_analyzer_destroy(a);
    }
    free(s);
    free(mags);
    return 0;
}
