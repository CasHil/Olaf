// SPDX-License-Identifier: AGPL-3.0-or-later
// Randomized Gbr_Grid cases: rust/olaf/src/gbr/grid/cases.rs runs the same
// generator and compares a hash of each case's output. Covers scales,
// sample rates, hops, signal lengths and feed patterns that the Olaf
// presets don't reach.
#include "gbr_grid.h"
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

/* A signal of len samples made of silence, noise, saws and clicks. */
static void signal(float *s, int64_t len) {
    int64_t t = 0;
    while (t < len) {
        int64_t n = 1 + below(12000);
        if (n > len - t) n = len - t;
        uint32_t kind = below(5);
        float gain = (float)(1 + below(1000)) / 1000.0f;
        int period = 2 + (int)below(400);
        for (int64_t i = 0; i < n; i++) {
            float v = 0.0f;
            if (kind == 1) v = (float)((int)below(65536) - 32768) / 32768.0f;
            else if (kind == 2) v = (float)((t + i) % period) * 2.0f / (float)period - 1.0f;
            else if (kind == 3) v = (t + i) % period == 0 ? 1.0f : 0.0f;
            else if (kind == 4) v = (float)((t + i) % period) * 2.0f / (float)period - 1.0f
                                    + (float)((int)below(256) - 128) / 512.0f;
            s[t + i] = v * gain;
        }
        t += n;
    }
}

static unsigned long long bits(double d) {
    uint64_t u;
    memcpy(&u, &d, 8);
    return (unsigned long long)u;
}

static const double rates[] = {8000.0, 16000.0, 22050.0, 44100.0, 1000.5};
static const double bands[] = {1.0, 2.0, 3.0, 6.0, 12.0, 17.0, 24.0, 48.0, 7.5, 36.0, 0.0, -2.0, 0.5};
static const int hops[] = {64, 128, 256, 300, 1024, 37, 4096, 512, 16, 0, -5};

static void drain(Gbr_Grid *g, uint64_t *h, int64_t *frames) {
    const Gbr_Grid_Frame *f;
    while ((f = gbr_grid_next(g)) != NULL) {
        uint64_t m = 0xcbf29ce484222325ULL;
        for (int b = 0; b < f->n_bands; b++) {
            uint32_t bits;
            memcpy(&bits, &f->mags[b], 4);
            m = fnv(m, bits);
        }
        printf("f %lld %lld %016llx\n", (long long)f->frame_index, (long long)f->sample_time,
               (unsigned long long)m);
        *h = fnv(*h, m);
        (*frames)++;
    }
}

int main(int argc, char **argv) {
    int cases = argc > 1 ? atoi(argv[1]) : 120;
    float *s = malloc(sizeof(float) * 80000);
    for (int c = 0; c < cases; c++) {
        rng = 0x9e3779b9u ^ (uint32_t)(c * 7919 + 1);
        Gbr_Grid_Config cfg;
        cfg.sample_rate = rates[below(5)];
        cfg.bands_per_octave = below(8) == 0 ? bands[10 + below(3)] : bands[below(10)];
        uint32_t lo = below(16);
        cfg.f_min = lo == 0 ? cfg.sample_rate * 0.5 : lo == 1 ? cfg.sample_rate * 0.49
                  : lo == 2 ? cfg.sample_rate * 0.25 : lo == 3 ? (double)(1 + below(40))
                  : cfg.sample_rate * (double)(1 + below(300)) / 2000.0;
        uint32_t ref = below(4);
        cfg.f_ref = ref == 0 ? 440.0 : ref == 1 ? cfg.f_min : ref == 2 ? cfg.sample_rate * 0.3
                  : (double)(50 + below(5000));
        cfg.hop_samples = below(10) == 0 ? hops[9 + below(2)] : hops[below(9)];
        uint32_t lk = below(6);
        int64_t len = lk == 0 ? (int64_t)below(3) : lk == 1 ? (int64_t)below(2000)
                    : 16000 + (int64_t)below(60000);
        printf("case %d sr %llx bpo %llx fmin %llx fref %llx hop %d len %lld\n", c,
               bits(cfg.sample_rate), bits(cfg.bands_per_octave), bits(cfg.f_min), bits(cfg.f_ref),
               cfg.hop_samples, (long long)len);
        Gbr_Grid *g = gbr_grid_new(&cfg);
        if (!g) {
            printf("invalid\n");
            continue;
        }
        int nb = gbr_grid_n_bands(g);
        printf("bands %d latency %lld block %lld\n", nb, (long long)gbr_grid_latency_samples(g),
               (long long)gbr_grid_block_samples(g));
        for (int b = -1; b <= nb; b++) printf("%llx ", bits(gbr_grid_band_frequency(g, b)));
        printf("\n");
        signal(s, len);
        uint64_t h = 0xcbf29ce484222325ULL;
        int64_t frames = 0;
        int64_t t = 0;
        while (t < len) {
            int64_t n = below(4) == 0 ? 0 : 1 + below(9000);
            if (n > len - t) n = len - t;
            int ok = gbr_grid_feed(g, s + t, n);
            t += n;
            printf("feed %lld %d %d\n", (long long)n, ok, gbr_grid_failed(g));
            drain(g, &h, &frames);
        }
        gbr_grid_flush(g);
        drain(g, &h, &frames);
        int late = gbr_grid_feed(g, s, 1 + below(5));
        printf("end %lld %016llx late %d %d\n", (long long)frames, (unsigned long long)h, late,
               gbr_grid_failed(g));
        gbr_grid_destroy(g);
    }
    free(s);
    return 0;
}
