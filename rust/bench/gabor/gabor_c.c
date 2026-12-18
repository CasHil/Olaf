// C side of gabor_check.sh: drive olaf_gabor_run and olaf_diagnostics the
// way the desktop CLI does, with the CLI's Gabor preset settings.
//   gabor_c diag  PRESET FILE.raw [spectra]
//   gabor_c cache PRESET FILE.raw CACHE META
//   gabor_c store|delete PRESET DBDIR FILE.raw...
//   gabor_c query PRESET DBDIR FILE.raw [live]
// OLAF_MAX_RESULTS, OLAF_MIN_MATCH, OLAF_KEEP_FOR and OLAF_EVERY override
// the reporting settings. OLAF_LOOKUP=0..5 picks the robust lookup, OLAF_CANDIDATES=1 reports
// candidates before acceptance.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "olaf_config.h"
#include "olaf_db.h"
#include "olaf_diagnostics.h"
#include "olaf_gabor.h"
#include "olaf_runner.h"

static void report(const struct Olaf_Alignment_Result *r, const char *path, double step) {
    printf("match id=%u count=%u q=%u..%u tf=%.17g pf=%.17g off=%.17g cov=%.17g score=%.17g amb=%d alt=%.17g,%.17g path=%s step=%.17g\n",
           r->id, r->count, r->query_start, r->query_stop, r->time_factor, r->pitch_factor, r->offset,
           r->coverage, r->score, r->ambiguous, r->alternative_offset, r->alternative_score, path, step);
}

static FILE *live_in;
static int live_read(void *ctx, float *out, int n) {
    (void)ctx;
    return (int)fread(out, sizeof(float), (size_t)n, live_in);
}

int main(int argc, char **argv) {
    if (argc < 4) return 2;
    const char *cmd = argv[1], *preset = argv[2];
    Olaf_Config *c = olaf_config_default();
    bool robust = !strcmp(preset, "robust");
    Olaf_Gabor_Config g = {.strategy = robust ? 4 : !strcmp(preset, "gabor-pair") ? 2 : 3,
        .bands = robust ? 36 : 24, .low = 100, .high = 4000, .reference = 440,
        .threshold = 0.05f, .lookup = robust ? OLAF_LOOKUP_ADAPTIVE : OLAF_LOOKUP_BROAD,
        .index_triplets = robust ? 2 : 5, .query_triplets = 5};
    /* Overrides for the checks: OLAF_LOOKUP=0..5, OLAF_CANDIDATES=1. */
    if (getenv("OLAF_LOOKUP")) g.lookup = (enum Olaf_Lookup)atoi(getenv("OLAF_LOOKUP"));
    if (getenv("OLAF_CANDIDATES")) g.candidates = true;
    if (strncmp(preset, "olaf", 4)) { /* The Gabor presets' settings; olaf keeps the defaults. */
        c->searchRange = 5;
        if (robust) c->filterSizeTime = 32; else c->minMatchCount = 32;
        c->minEventPointMagnitude = robust ? 0.00001f : 0.0001f;
        c->filterSizeFrequency = robust ? 13 : 9;
        c->halfFilterSizeFrequency = c->filterSizeFrequency / 2;
        c->halfFilterSizeTime = c->filterSizeTime / 2;
    }
    /* Reporting overrides: OLAF_MAX_RESULTS, OLAF_MIN_MATCH, OLAF_KEEP_FOR, OLAF_EVERY. */
    if (getenv("OLAF_MAX_RESULTS")) c->maxResults = (size_t)atoi(getenv("OLAF_MAX_RESULTS"));
    if (getenv("OLAF_MIN_MATCH")) c->minMatchCount = atoi(getenv("OLAF_MIN_MATCH"));
    if (getenv("OLAF_KEEP_FOR")) c->keepMatchesFor = (float)atof(getenv("OLAF_KEEP_FOR"));
    if (getenv("OLAF_EVERY")) c->printResultEvery = (float)atof(getenv("OLAF_EVERY"));
    const char *profile = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    if (!strcmp(cmd, "diag")) {
        /* Edge settings: OLAF_BANDS, OLAF_LOW, OLAF_HIGH, OLAF_REF, OLAF_SR, OLAF_HOP, OLAF_INDEX. */
        if (getenv("OLAF_BANDS")) g.bands = atoi(getenv("OLAF_BANDS"));
        if (getenv("OLAF_LOW")) g.low = atoi(getenv("OLAF_LOW"));
        if (getenv("OLAF_HIGH")) g.high = atoi(getenv("OLAF_HIGH"));
        if (getenv("OLAF_REF")) g.reference = atoi(getenv("OLAF_REF"));
        if (getenv("OLAF_SR")) c->audioSampleRate = atoi(getenv("OLAF_SR"));
        if (getenv("OLAF_HOP")) c->audioStepSize = atoi(getenv("OLAF_HOP"));
        if (getenv("OLAF_INDEX")) g.index_triplets = atoi(getenv("OLAF_INDEX"));
        bool ok = olaf_diagnostics_print_index(c, argv[3], preset, profile, g.bands, g.low, g.high,
                                              g.reference, g.index_triplets, argc > 4);
        printf("ok=%d\n", ok);
        return 0;
    }
    Olaf_Gabor_Stats stats;
    if (!strcmp(cmd, "cache")) {
        FILE *cache = fopen(argv[4], "w"), *meta = fopen(argv[5], "w");
        bool ok = olaf_gabor_run(&g, c, OLAF_RUNNER_MODE_CACHE, argv[3], argv[3], NULL, cache, meta, NULL, &stats);
        fclose(cache); fclose(meta);
        printf("ok=%d fingerprints=%zu duration=%.17g\n", ok, stats.fingerprints, stats.duration);
        return 0;
    }
    bool query = !strcmp(cmd, "query");
    int mode = query ? OLAF_RUNNER_MODE_QUERY : !strcmp(cmd, "delete") ? OLAF_RUNNER_MODE_DELETE : OLAF_RUNNER_MODE_STORE;
    Olaf_DB *db = olaf_db_new(argv[3], query);
    for (int i = 4; i < argc; ++i) {
        if (query && !strcmp(argv[i], "live")) continue;
        bool live = query && i + 1 < argc && !strcmp(argv[i + 1], "live");
        if (live) {
            live_in = fopen(argv[i], "rb");
            c->pcmRead = live_read;
        }
        bool ok = olaf_gabor_run(&g, c, mode, live ? NULL : argv[i], argv[i], db, NULL, NULL, report, &stats);
        if (live) { fclose(live_in); c->pcmRead = NULL; }
        printf("%s ok=%d fingerprints=%zu duration=%.17g\n", argv[i], ok, stats.fingerprints, stats.duration);
    }
    olaf_db_destroy(db);
    return 0;
}
