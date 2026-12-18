// SPDX-License-Identifier: AGPL-3.0-or-later
// Randomized cases for olaf_gabor.c's report bookkeeping (better, remember,
// continuing): rust/olaf/src/gabor/runner.rs runs the same generator and
// compares a hash of each case's output.
#include "olaf_gabor.c"
#include <stdio.h>

static uint32_t rng;
static uint32_t below(uint32_t n) {
    rng ^= rng << 13;
    rng ^= rng >> 17;
    rng ^= rng << 5;
    return rng % n;
}

static struct Olaf_Alignment_Result random_result(void) {
    static const double scores[] = {0.5, 0.6, 0.7};
    static const double factors[] = {1.0, 1.01, 1.02, 1.03, 0.98};
    static const double pitches[] = {1.0, 1.05, 1.0594630943592953, 1.06, 0.95};
    struct Olaf_Alignment_Result r = {0};
    r.id = 1 + below(6);
    r.count = 1 + below(5);
    r.score = scores[below(3)];
    r.query_start = below(100);
    r.query_stop = r.query_start + below(100);
    r.offset = (double)below(400) - 200.0;
    r.time_factor = factors[below(5)];
    r.pitch_factor = pitches[below(5)];
    return r;
}

int main(int argc, char **argv) {
    int cases = argc > 1 ? atoi(argv[1]) : 200;
    struct Olaf_Alignment_Result kept[8];
    for (int c = 0; c < cases; c++) {
        rng = 0x2545f491u ^ (uint32_t)(c * 2654435761u);
        size_t cap = 1 + below(5);
        struct Olaf_Gabor_Reports reports = {.kept = kept, .count = 0};
        printf("case %d cap=%zu\n", c, cap);
        for (int k = 0; k < 25; k++) {
            struct Olaf_Alignment_Result x = random_result();
            struct Olaf_Alignment_Result y = random_result();
            printf(" better=%d", better(x, y));
            remember(&reports, cap, x);
            for (size_t i = 0; i < reports.count; i++) printf(" %u:%u", kept[i].id, kept[i].count);
            printf("\n");
        }
        printf(" continuing");
        for (int k = 0; k < 40; k++) {
            struct Olaf_Alignment_Result current = random_result();
            double step = below(2) ? 0.016 : 0.008;
            printf(" %d", continuing(&reports, current, step));
        }
        printf("\n");
    }
    return 0;
}
