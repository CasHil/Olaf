// SPDX-License-Identifier: AGPL-3.0-or-later
// Randomized geometry and alignment cases: rust/olaf/src/geometry/cases.rs
// runs the same generator and compares its output with what this prints.
// Uses a sorted in-memory index in place of LMDB, as upstream's
// support/test/olaf_geometry_tests.c does.
#include "olaf_geometry.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct Olaf_DB {
    struct Olaf_DB_Hit *rows;
    size_t n, cap;
    bool fail;
};

size_t olaf_db_range(Olaf_DB *db, uint64_t lo, uint64_t hi, struct Olaf_DB_Hit *out, size_t cap) {
    if (db->fail) return SIZE_MAX;
    size_t a = 0, b = db->n;
    while (a < b) {
        size_t m = (a + b) / 2;
        if (db->rows[m].key < lo) a = m + 1; else b = m;
    }
    size_t n = 0;
    for (size_t i = a; i < db->n && db->rows[i].key <= hi; i++) {
        if (n == cap) return cap + 1;
        out[n++] = db->rows[i];
    }
    return n;
}

static int by_key(const void *x, const void *y) {
    const struct Olaf_DB_Hit *a = x, *b = y;
    if (a->key != b->key) return a->key < b->key ? -1 : 1;
    if (a->value != b->value) return a->value < b->value ? -1 : 1;
    return 0;
}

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

struct Keys {
    uint64_t key[20000];
    uint32_t frame[20000];
    size_t n;
};

static bool collect(void *ctx, uint64_t key, uint32_t frame) {
    struct Keys *k = ctx;
    if (k->n == 20000) return false;
    k->key[k->n] = key;
    k->frame[k->n++] = frame;
    return true;
}

struct Peak { int64_t frame; int bin; float power; };

/* A recording: peaks in time order, a few per frame, bins clustered. */
static size_t song(struct Peak *p, size_t count, int lo, int hi) {
    int64_t t = below(20);
    int bin = lo + (int)below((uint32_t)(hi - lo + 1));
    for (size_t i = 0; i < count; i++) {
        t += below(9) == 0 ? 0 : 1 + below(7);
        uint32_t r = below(16);
        if (r < 6) bin += (int)below(9) - 4;
        else if (r < 15) bin = lo + (int)below((uint32_t)(hi - lo + 1));
        else bin = below(2) ? 0 : 511;
        if (bin < 0) bin = 0;
        if (bin > 511) bin = 511;
        p[i] = (struct Peak){t, bin, (float)(1 + below(999)) / 37.0f};
    }
    return count;
}

static bool feed(Olaf_Geometry *g, const struct Peak *p, size_t n, uint64_t *h) {
    bool ok = true;
    for (size_t i = 0; i < n; i++) {
        bool r = olaf_geometry_peak(g, p[i].frame, p[i].bin, p[i].power);
        *h = fnv(*h, r);
        ok = ok && r;
    }
    bool r = olaf_geometry_flush(g);
    *h = fnv(*h, r);
    return ok && r;
}

static Olaf_Geometry *geometry(int strategy, int bands, int fanout, struct Keys *k) {
    k->n = 0;
    return fanout ? olaf_geometry_invariant_new(bands, fanout, collect, k)
                  : olaf_geometry_new(strategy, bands, collect, k);
}

static void bits(const char *name, double v) {
    uint64_t u;
    memcpy(&u, &v, 8);
    printf(" %s=%016llx", name, (unsigned long long)u);
}

static void result(const struct Olaf_Alignment_Result *r) {
    printf("  id=%u count=%u q=%u..%u", r->id, r->count, r->query_start, r->query_stop);
    bits("tf", r->time_factor);
    bits("pf", r->pitch_factor);
    bits("off", r->offset);
    bits("cov", r->coverage);
    bits("score", r->score);
    printf(" amb=%d", r->ambiguous);
    if (r->ambiguous) {
        bits("aoff", r->alternative_offset);
        bits("ascore", r->alternative_score);
    }
    printf("\n");
}

static uint64_t evidence_hash;
static void evidence(void *ctx, uint32_t q, uint64_t key, uint32_t frame) {
    (void)ctx;
    evidence_hash = fnv(fnv(fnv(evidence_hash, q), key), frame);
}

static struct Keys keys, query;
static struct Peak peaks[4][3000], shaped[3000];

int main(int argc, char **argv) {
    int cases = argc > 1 ? atoi(argv[1]) : 60;
    Olaf_DB db = {0};
    db.cap = 1 << 20;
    db.rows = malloc(db.cap * sizeof *db.rows);
    for (int c = 0; c < cases; c++) {
        rng = 0x9e3779b9u ^ (uint32_t)(c * 2654435761u);
        int strategy = 2 + (int)below(3);
        if (c % 3 == 0) strategy = 4;
        static const int band_choices[] = {12, 24, 36, 48, 96, 300};
        int bands = band_choices[below(6)];
        int fanout = strategy == 4 && below(2) ? 1 + (int)below(10) : 0;
        int range = (int)below(9);
        int songs = 1 + (int)below(4);
        int lo = (int)below(200), hi = lo + 20 + (int)below(300);
        if (hi > 511) hi = 511;
        printf("case %d strategy=%d bands=%d fanout=%d range=%d songs=%d bins=%d..%d\n", c,
               strategy, bands, fanout, range, songs, lo, hi);
        db.n = 0;
        db.fail = false;
        size_t lengths[4];
        for (int s = 0; s < songs; s++) {
            size_t n = 200 + below(500);
            lengths[s] = song(peaks[s], n, lo, hi);
            /* Repeated material: the second half copies the first. */
            if (below(3) == 0) {
                int64_t shift = peaks[s][n / 2].frame - peaks[s][0].frame + 1 + below(50);
                for (size_t i = n / 2; i < n; i++) {
                    peaks[s][i] = peaks[s][i - n / 2];
                    peaks[s][i].frame += shift;
                }
            }
            Olaf_Geometry *g = geometry(strategy, bands, fanout, &keys);
            uint64_t h = 0xcbf29ce484222325ULL;
            bool ok = feed(g, peaks[s], n, &h);
            for (size_t i = 0; i < keys.n; i++) {
                h = fnv(fnv(h, keys.key[i]), keys.frame[i]);
                if (db.n < db.cap)
                    db.rows[db.n++] = (struct Olaf_DB_Hit){keys.key[i], ((uint64_t)keys.frame[i] << 32) | (uint32_t)(s + 1)};
            }
            printf(" song %d peaks=%zu ok=%d keys=%zu hash=%016llx\n", s + 1, n, ok, keys.n,
                   (unsigned long long)h);
            olaf_geometry_destroy(g);
        }
        /* Many copies of one key from another recording: saturates ranges. */
        if (below(3) == 0 && keys.n) {
            uint32_t copies = 200 + below(1500);
            for (uint32_t i = 0; i < copies; i++)
                db.rows[db.n++] = (struct Olaf_DB_Hit){keys.key[below((uint32_t)keys.n)], ((uint64_t)i << 32) | 99};
        }
        qsort(db.rows, db.n, sizeof *db.rows, by_key);
        for (int qn = 0; qn < 3; qn++) {
            int s = (int)below((uint32_t)songs);
            size_t start = below((uint32_t)(lengths[s] / 2)), len = 60 + below(200);
            if (start + len > lengths[s]) len = lengths[s] - start;
            uint32_t num = 90 + below(21), den = 100;
            int shift = strategy == 4 ? (int)below(9) - 4 : 0;
            int64_t base = peaks[s][start].frame;
            size_t m = 0;
            for (size_t i = 0; i < len; i++) {
                if (below(10) == 0) continue;
                struct Peak p = peaks[s][start + i];
                p.frame = (p.frame - base) * num / den + 3;
                p.bin += shift;
                if (p.bin < 0 || p.bin > 511) continue;
                if (below(12) == 0) p.bin = (int)below(512);
                shaped[m++] = p;
            }
            int qfan = strategy == 4 ? 1 + (int)below(10) : 0;
            Olaf_Geometry *g = qfan ? olaf_geometry_query_new(bands, qfan, collect, &query)
                                    : geometry(strategy, bands, 0, &query);
            query.n = 0;
            uint64_t h = 0xcbf29ce484222325ULL;
            feed(g, shaped, m, &h);
            olaf_geometry_destroy(g);
            for (size_t i = 0; i < query.n; i++) h = fnv(fnv(h, query.key[i]), query.frame[i]);
            printf(" query %d song=%d start=%zu len=%zu speed=%u shift=%d fanout=%d keys=%zu hash=%016llx\n",
                   qn, s + 1, start, len, num, shift, qfan, query.n, (unsigned long long)h);
            /* Saturate a few of the query's ranges, or flood the history. */
            uint32_t mode = below(4);
            if (mode == 0 && query.n) {
                for (uint32_t r = 1 + below(3); r > 0; r--) {
                    uint64_t key = query.key[below((uint32_t)query.n)];
                    for (uint32_t i = 1025 + below(200); i > 0; i--)
                        db.rows[db.n++] = (struct Olaf_DB_Hit){key, ((uint64_t)i << 32) | 98};
                }
            } else if (mode == 1) {
                for (size_t i = 0; i < query.n && i < 140; i++)
                    for (uint32_t j = 0; j < 520; j++)
                        db.rows[db.n++] = (struct Olaf_DB_Hit){query.key[i], ((uint64_t)(i * 7 + j % 3) << 32) | (1000 + j)};
            }
            if (mode < 2) qsort(db.rows, db.n, sizeof *db.rows, by_key);
            printf(" mode %u rows=%zu\n", mode, db.n);
            int lookups = strategy == 4 && mode != 1 ? 6 : 1;
            for (int l = 0; l < lookups; l++) {
                Olaf_Alignment *a = olaf_alignment_new(&db, strategy, bands, range);
                bool set = olaf_alignment_set_lookup(a, (enum Olaf_Lookup)l);
                uint64_t ah = 0xcbf29ce484222325ULL;
                size_t fail_at = below(8) == 0 ? below((uint32_t)query.n + 1) : SIZE_MAX;
                for (size_t i = 0; i < query.n; i++) {
                    if (i == fail_at) db.fail = true;
                    bool r = olaf_alignment_add_traced(a, query.key[i], query.frame[i], (uint32_t)i);
                    ah = fnv(ah, r);
                }
                db.fail = false;
                struct Olaf_Alignment_Stats st = olaf_alignment_stats(a);
                printf("  lookup %d set=%d adds=%016llx scans=%llu hits=%llu suppressed=%llu dropped=%llu\n", l,
                       set, (unsigned long long)ah, (unsigned long long)st.scans,
                       (unsigned long long)st.hits, (unsigned long long)st.suppressed_ranges,
                       (unsigned long long)st.dropped_hits);
                struct Olaf_Alignment_Result out[4];
                size_t cap = below(5);
                size_t n = olaf_alignment_results(a, out, cap);
                printf("  results cap=%zu n=%zu\n", cap, n);
                for (size_t i = 0; i < n; i++) {
                    result(&out[i]);
                    evidence_hash = 0xcbf29ce484222325ULL;
                    bool e = olaf_alignment_evidence(a, &out[i], evidence, NULL);
                    printf("  evidence %d %016llx\n", e, (unsigned long long)evidence_hash);
                }
                double step = (double)(1 + below(20)) / 1000.0;
                uint32_t minimum = below(12);
                n = olaf_alignment_results_timed(a, out, 4, step, minimum);
                printf("  timed minimum=%u n=%zu\n", minimum, n);
                for (size_t i = 0; i < n; i++) result(&out[i]);
                olaf_alignment_destroy(a);
            }
        }
    }
    free(db.rows);
    return 0;
}
