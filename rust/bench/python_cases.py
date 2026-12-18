"""Exercise libolaf.so through upstream's Python wrapper and its CFFI module.

Run by python_check.sh once with the C library and once with the Rust one;
the two runs must print the same bytes. Everything a call returns or prints
is written out: wrapper results, the extraction outputs, stdout and stderr of
the library, errno values and index dumps.

    python python_cases.py CORPUS_DIR WORK_DIR

Run it from targets/python-wrapper (it imports olaf and olaf_cffi) with HOME
pointing at an empty directory.
"""
import hashlib
import os
import sys

import numpy as np
from olaf import Olaf, OlafCommand
from olaf_cffi import ffi, lib

RATE = 16000
corpus, work = sys.argv[1], sys.argv[2]
home = os.environ["HOME"]


def out(*parts):
    print(*parts, flush=False)


def digest(values, dtype):
    data = np.asarray(values, dtype=dtype).tobytes()
    return f"{len(values)} {hashlib.sha256(data).hexdigest()}"


def audio(name, seconds=None):
    y = np.fromfile(os.path.join(corpus, name + ".raw"), dtype="<f4")
    return y if seconds is None else y[: int(seconds * RATE)]


names = sorted(f[:-4] for f in os.listdir(corpus) if f.endswith(".raw"))

# --- The wrapper, as its users call it ---------------------------------------
os.makedirs(os.path.join(home, ".olaf", "db"))
for name in names[:12]:
    out("store", name, Olaf(OlafCommand.STORE, name).do(y=audio(name, 60)))
for name in names:
    y = audio(name)
    start = min(7 * RATE, max(0, len(y) - 12 * RATE))
    excerpt = y[start : start + 10 * RATE] * 0.8
    out("query", name, Olaf(OlafCommand.QUERY, name + "-excerpt").do(y=excerpt))
noise = np.random.default_rng(7).standard_normal(RATE * 15).astype(np.float32) * 0.1
out("query noise", Olaf(OlafCommand.QUERY, "noise").do(y=noise))
out("query silence", Olaf(OlafCommand.QUERY, "silence").do(y=np.zeros(RATE * 5, np.float32)))
out("query short", Olaf(OlafCommand.QUERY, "short").do(y=noise[:1000]))
for name in names[:4]:
    y = audio(name, 20)
    eps = Olaf(OlafCommand.EXTRACT_EVENT_POINTS, name).do(y=y)
    out("event points", name, digest(eps, np.int64), eps[:5])
    fps = Olaf(OlafCommand.EXTRACT_FINGERPRINTS, name).do(y=y)
    out("fingerprints", name, digest(fps, np.float64), fps[:3])
    mags = Olaf(OlafCommand.EXTRACT_MAGNITUDES, name).do(y=y)
    out("magnitudes", name, digest(mags, np.float32))
# Decoding a file with librosa, as the README's example does.
ogg = os.path.join(corpus, "..", "librosa-data", "audio", "Kevin_MacLeod_-_Vibe_Ace.hq.ogg")
if os.path.exists(ogg):
    out("store ogg", Olaf(OlafCommand.STORE, ogg).do(duration=20))
    out("query ogg", Olaf(OlafCommand.QUERY, ogg).do(duration=8))

# --- Configurations ------------------------------------------------------------
fields = [f for f, _ in ffi.typeof("Olaf_Config").fields]


def show_config(label, c):
    values = []
    for f in fields:
        v = getattr(c, f)
        if f == "dbFolder":
            v = ffi.string(v).decode().replace(home, "$HOME")
        elif f in ("pcmRead", "pcmContext"):
            v = v == ffi.NULL
        values.append(f"{f}={v}")
    out(label, " ".join(values), "bytes", lib.olaf_features_bytes(c))


for make in ("default", "test", "esp_32", "mem"):
    c = getattr(lib, "olaf_config_" + make)()
    show_config(make, c)
    lib.olaf_config_destroy(c)
lib.olaf_config_destroy(ffi.NULL)

bad = [
    ("audioBlockSize", 512), ("bytesPerAudioSample", 2), ("audioStepSize", 0),
    ("audioSampleRate", 0), ("maxEventPoints", 0), ("eventPointThreshold", 60),
    ("filterSizeTime", 1), ("halfFilterSizeTime", 3), ("filterSizeFrequency", 0),
    ("halfFilterSizeFrequency", 3), ("minFrequencyBin", 600), ("maxFrequencyBin", 8),
    ("minEventPointMagnitude", float("nan")), ("numberOfEPsPerFP", 4),
    ("minTimeDistance", 0), ("minFreqDistance", -1), ("maxFingerprints", 0),
    ("maxEventPointUsages", 0), ("maxResults", 0), ("maxDBCollisions", 0),
    ("searchRange", -1), ("minPairFrameRuns", 6), ("minMatchCount", 0),
    ("minMatchTimeDiff", -1.0), ("keepMatchesFor", float("inf")),
    ("printResultEvery", 1e12),
]
for field, value in bad:
    c = lib.olaf_config_default()
    setattr(c, field, value)
    sys.stdout.flush()
    results = []
    for make in ("olaf_fft_new", "olaf_ep_extractor_new", "olaf_fp_extractor_new",
                 "olaf_fp_extractor_query_new"):
        p = getattr(lib, make)(c)
        results.append((make, p == ffi.NULL, ffi.errno if p == ffi.NULL else 0))
        if p != ffi.NULL:
            {"olaf_fft_new": lib.olaf_fft_destroy, "olaf_ep_extractor_new": lib.olaf_ep_extractor_destroy}.get(
                make, lib.olaf_fp_extractor_destroy)(p)
    m = lib.olaf_fp_matcher_new(c, ffi.NULL, ffi.NULL)
    results.append(("matcher", m == ffi.NULL, ffi.errno if m == ffi.NULL else 0))
    if m != ffi.NULL:
        lib.olaf_fp_matcher_destroy(m)
    out("invalid", field, results, "bytes", lib.olaf_features_bytes(c))
    lib.olaf_config_destroy(c)
out("bytes NULL", lib.olaf_features_bytes(ffi.NULL))

# --- Stand-alone FFT, peak detector and fingerprint extractor ----------------


def blocks(y, c):
    n, step = c.audioBlockSize, c.audioStepSize
    for i in range(0, len(y) - n + 1, step):
        yield np.array(y[i : i + n], dtype=np.float32)


def standalone(label, c, y, query, power):
    fft = lib.olaf_fft_new(c)
    ep = lib.olaf_ep_extractor_new(c)
    fp = (lib.olaf_fp_extractor_query_new if query else lib.olaf_fp_extractor_new)(c)
    found, mags = [], []
    for t, block in enumerate(blocks(y, c)):
        buf = ffi.from_buffer("float[]", block)
        lib.olaf_fft_forward(fft, buf)
        if power:
            spectrum = np.array([block[2 * j] ** 2 + block[2 * j + 1] ** 2 for j in range(512)], np.float32)
            eps = lib.olaf_ep_extractor_extract_power(ep, ffi.from_buffer("float[]", spectrum), t)
        else:
            eps = lib.olaf_ep_extractor_extract(ep, buf, t)
        mags.append(np.frombuffer(ffi.buffer(lib.olaf_ep_extractor_mags(ep), 2048), np.float32).copy())
        if eps.eventPointIndex > c.eventPointThreshold:
            prints = lib.olaf_fp_extractor_extract(fp, eps, t)
            for i in range(prints.fingerprintIndex):
                f = prints.fingerprints[i]
                found.append([lib.olaf_fp_extractor_hash(f), f.timeIndex1, f.frequencyBin1, f.magnitude1,
                              f.timeIndex3, f.frequencyBin3, f.magnitude3])
            if t % 3:  # Sometimes leave the batch for the next pass to append to.
                prints.fingerprintIndex = 0
            out(label, "pass", t, "points left", eps.eventPointIndex, "prints", prints.fingerprintIndex)
    out(label, "fingerprints", digest(found, np.float64), "total", lib.olaf_fp_extractor_total(fp))
    out(label, "magnitudes", digest(mags, np.float32))
    lib.olaf_fp_extractor_destroy(fp)
    lib.olaf_ep_extractor_destroy(ep)
    lib.olaf_fft_destroy(fft)


y = audio(names[0], 6)
for preset, query, power, verbose in (("default", False, False, False), ("default", True, True, False),
                                      ("esp_32", False, False, False), ("esp_32", True, False, True),
                                      ("default", False, False, True)):
    c = getattr(lib, "olaf_config_" + preset)()
    c.verbose = verbose
    if verbose:
        c.eventPointThreshold = 12
    if preset == "default" and verbose:
        c.maxFingerprints = 5  # The capacity warning.
        c.sqrtMagnitude = True
    sys.stdout.flush()
    standalone(f"{preset} query={query} power={power} verbose={verbose}", c, y[: RATE * (3 if verbose else 6)], query, power)
    lib.olaf_config_destroy(c)
sys.stdout.flush()
point = ffi.new("Olaf_Event_Point *", [12, 34, 0.123456, 2])
lib.olaf_ep_extractor_print_ep(point[0])
fp = ffi.new("Olaf_Fingerprint *", [10, 1, 0.5, 20, 5, 1.25, 30, 9, 2.0625])
lib.olaf_fp_extractor_print(fp[0])
out("hash", lib.olaf_fp_extractor_hash(fp[0]))

# --- The feature stream with caller storage ----------------------------------
c = lib.olaf_config_default()
for case in ("bind", "init", "power", "failed", "empty", "small", "unaligned", "null reader"):
    reader = ffi.new("Olaf_Feature_Reader *")
    reader.query = case == "power"
    reader.power = case == "power"
    size = lib.olaf_features_bytes(c)
    if case == "init":
        lib.olaf_config_destroy(c)
        c = lib.olaf_config_esp_32()  # Within the fixed capacities.
        memory = ffi.new("char[]", 200000)
        stream = lib.olaf_features_init(ffi.cast("Olaf_Feature_Stream *", memory), c, reader)
    else:
        memory = ffi.new("char[]", size + 8)
        at = memory + (1 if case == "unaligned" else 0)
        stream = lib.olaf_features_bind(at, size - 1 if case == "small" else size, c,
                                        ffi.NULL if case == "null reader" else reader)
    if stream == ffi.NULL:
        out("features", case, "NULL")
        continue
    frames = list(blocks(audio(names[1], 4), c))
    if case == "failed":
        reader.failed = True
    if case == "empty":
        frames = []
    reader.closed = not frames
    batch = ffi.new("Olaf_Feature_Batch *")
    index, log, keep = 0, [], None
    for _ in range(100000):
        status = lib.olaf_features_next(stream, batch)
        mags = np.frombuffer(ffi.buffer(lib.olaf_features_magnitudes(stream), 2048), np.float32)
        peaks = [(batch.peaks[i].timeIndex, batch.peaks[i].frequencyBin, batch.peaks[i].magnitude)
                 for i in range(batch.peak_count)]
        combo = [(batch.combination[i].timeIndex, batch.combination[i].usages) for i in range(batch.combination_count)]
        view = lib.olaf_features_view(batch)
        prints = [lib.olaf_fp_extractor_hash(view.fingerprints[i]) for i in range(view.fingerprintIndex)]
        log.append((status, peaks, combo, prints, float(mags.sum())))
        if status in (lib.OLAF_EOF, lib.OLAF_ERROR):
            break
        if status == lib.OLAF_NEED_INPUT:
            if case == "power":
                spectrum = np.array([frames[index][2 * j] ** 2 for j in range(512)], np.float32)
                keep = spectrum
            else:
                keep = frames[index].copy()
                lib.olaf_fft_forward(lib.olaf_fft_new(c), ffi.from_buffer("float[]", keep))
            reader.frames = ffi.from_buffer("float[]", keep)
            reader.count = 1
            index += 1
            reader.closed = index == len(frames)
    totals = lib.olaf_features_totals(stream)
    out("features", case, digest([str(x) for x in log], "U"), log[-3:],
        [totals.frames, totals.peaks, totals.fingerprints, totals.peak_overflows, totals.fingerprint_overflows])
    out("after end", lib.olaf_features_next(stream, batch), lib.olaf_features_next(ffi.NULL, batch))
    lib.olaf_features_reset(stream, reader)
    out("after reset", lib.olaf_features_totals(stream).frames, lib.olaf_features_next(stream, batch))
    lib.olaf_features_reset(stream, ffi.NULL)
    out("reset without reader", lib.olaf_features_next(stream, batch))
    if case == "init":
        lib.olaf_config_destroy(c)
        c = lib.olaf_config_default()
lib.olaf_config_destroy(c)

# --- The index ---------------------------------------------------------------
folder = os.path.join(work, "index")
os.makedirs(folder)
c = lib.olaf_config_esp_32()
cfolder = ffi.new("char[]", folder.encode())
db = lib.olaf_db_new(cfolder, False)
out("profile empty", lib.olaf_db_profile(db, b"fft-test", False), lib.olaf_db_profile(db, b"fft-test", False),
    lib.olaf_db_profile(db, b"other", True), lib.olaf_db_profile(db, b"", True), lib.olaf_db_profile(db, ffi.NULL, True))


def store(db, c, name, y, ident):
    writer = lib.olaf_fp_db_writer_new(db, ident)
    reader = ffi.new("Olaf_Feature_Reader *")
    memory = ffi.new("char[]", lib.olaf_features_bytes(c))
    stream = lib.olaf_features_bind(memory, len(memory), c, reader)
    fft = lib.olaf_fft_new(c)
    frames = list(blocks(y, c))
    batch, view, index = ffi.new("Olaf_Feature_Batch *"), ffi.new("Olaf_Fingerprints *"), 0
    reader.closed = not frames
    while True:
        status = lib.olaf_features_next(stream, batch)
        if status == lib.OLAF_EOF:
            break
        if status == lib.OLAF_NEED_INPUT:
            keep = frames[index].copy()
            lib.olaf_fft_forward(fft, ffi.from_buffer("float[]", keep))
            reader.frames, reader.count = ffi.from_buffer("float[]", keep), 1
            index += 1
            reader.closed = index == len(frames)
            continue
        if batch.fingerprint_count:
            view[0] = lib.olaf_features_view(batch)
            lib.olaf_fp_db_writer_store(writer, view)
            assert view.fingerprintIndex == 0
    meta = ffi.new("Olaf_Resource_Metadata *")
    meta.duration = index * c.audioStepSize / c.audioSampleRate
    meta.fingerprints = lib.olaf_features_totals(stream).fingerprints
    meta.path = name.encode()
    key = ffi.new("uint32_t *", ident)
    lib.olaf_db_store_meta_data(db, key, meta)
    lib.olaf_fp_db_writer_destroy(writer, True)
    lib.olaf_fft_destroy(fft)


for i, name in enumerate(names[:6]):
    store(db, c, name, audio(name, 30), 1000 + i)
lib.olaf_db_destroy(db)

hits = ffi.new("struct Olaf_DB_Hit[]", 40)
results = ffi.new("uint64_t[]", 50)
db = lib.olaf_db_new(cfolder, True)
second = lib.olaf_db_new(cfolder, True)  # Shares the environment.
storage = ffi.new("Olaf_DB_Storage *")
out("storage", lib.olaf_db_storage(db, storage), storage.entries, storage.page_size, storage.depth,
    lib.olaf_db_storage(ffi.NULL, storage))
stats = lib.olaf_db_stats_struct(db)
out("stats", stats.song_count, stats.total_duration, stats.total_fingerprints)
for lo, hi, cap in ((0, 2**34, 40), (5000, 900000, 3), (900000, 5000, 10), (0, 2**34, 0)):
    n = lib.olaf_db_range(second, lo, hi, hits if cap else ffi.NULL, cap)
    out("range", lo, hi, cap, n, [(hits[i].key, hits[i].value) for i in range(min(n, cap))])
out("range errors", lib.olaf_db_range(ffi.NULL, 0, 1, hits, 1), lib.olaf_db_range(db, 0, 1, ffi.NULL, 1))
first_key = hits[0].key
for lo, hi in ((first_key, first_key), (0, 2**34), (2**40, 2**41)):
    n = lib.olaf_db_find(db, lo, hi, results, 50)
    out("find", lo, hi, n, [results[i] for i in range(n)], lib.olaf_db_find_single(second, lo, hi))
for ident in (1000, 1003, 77):
    key = ffi.new("uint32_t *", ident)
    meta = ffi.new("Olaf_Resource_Metadata *")
    sys.stdout.flush()
    lib.olaf_db_find_meta_data(db, key, meta)
    out("meta", ident, lib.olaf_db_has_meta_data(db, key), meta.duration, meta.fingerprints, ffi.string(meta.path))
seen = []


@ffi.callback("Olaf_DB_Visitor")
def visit(context, ident, row):
    seen.append((ident, row.duration, row.fingerprints, ffi.string(row.path)))
    return len(seen) < 4


out("visit", lib.olaf_db_visit_metadata(db, visit, ffi.NULL), seen, lib.olaf_db_visit_metadata(db, ffi.NULL, ffi.NULL))
out("profile readonly", lib.olaf_db_profile(db, b"fft-test", False), lib.olaf_db_profile(db, b"zzz", False))
sys.stdout.flush()
lib.olaf_db_stats_meta_data(db, True)
lib.olaf_db_print_stats(db, False)
lib.olaf_db_destroy(second)

# Matching with interim reports and a header, as the ESP32 sketch does.
header = ffi.new("char[]", b"-- interim --\n")
for printer in (True, False):
    matcher = lib.olaf_fp_matcher_new(c, db, ffi.addressof(lib, "olaf_fp_matcher_callback_print_result")
                                      if printer else lib.olaf_python_wrapper_handle_result)
    if printer:
        lib.olaf_fp_matcher_set_header(matcher, header)
    lib.olaf_fp_matcher_print_header(matcher)
    reader = ffi.new("Olaf_Feature_Reader *")
    reader.query = True
    memory = ffi.new("char[]", lib.olaf_features_bytes(c))
    stream = lib.olaf_features_bind(memory, len(memory), c, reader)
    fft = lib.olaf_fft_new(c)
    y = audio(names[2], 30)[RATE * 5 : RATE * 25]
    frames = list(blocks(y, c))
    batch, view, index = ffi.new("Olaf_Feature_Batch *"), ffi.new("Olaf_Fingerprints *"), 0
    while True:
        status = lib.olaf_features_next(stream, batch)
        if status == lib.OLAF_EOF:
            break
        if status == lib.OLAF_NEED_INPUT:
            keep = frames[index].copy()
            lib.olaf_fft_forward(fft, ffi.from_buffer("float[]", keep))
            reader.frames, reader.count = ffi.from_buffer("float[]", keep), 1
            index += 1
            reader.closed = index == len(frames)
            continue
        if batch.fingerprint_count:
            view[0] = lib.olaf_features_view(batch)
            lib.olaf_fp_matcher_match(matcher, view)
    lib.olaf_fp_matcher_print_results(matcher)
    lib.olaf_fp_matcher_destroy(matcher)
    lib.olaf_fft_destroy(fft)
    sys.stdout.flush()
lib.olaf_fp_matcher_destroy(ffi.NULL)
out("wrapper callback results", Olaf.results)
lib.olaf_fp_matcher_callback_print_result(3, 1.005, 2.125, b"some path", 7, 0.0, -1.5)
lib.olaf_db_destroy(db)

# Writes that are rolled back, deletes and the verbose posting dump.
db = lib.olaf_db_new(cfolder, False)
key = ffi.new("uint32_t *", 1001)
lib.olaf_db_delete_meta_data(db, key)
keys = ffi.new("uint64_t[]", [5, 6, 7])
values = ffi.new("uint64_t[]", [(9 << 32) | 1, (10 << 32) | 1, (11 << 32) | 2])
lib.olaf_db_store(db, keys, values, 3)
lib.olaf_db_delete(db, keys, values, 1)
lib.olaf_db_abort(db)
db = lib.olaf_db_new(cfolder, False)
out("after abort", lib.olaf_db_has_meta_data(db, key), lib.olaf_db_find_single(db, 5, 7))
lib.olaf_db_delete_meta_data(db, key)
lib.olaf_db_store(db, keys, values, 3)
lib.olaf_db_delete(db, keys, values, 1)
writer = lib.olaf_fp_db_writer_new(db, 99)
prints = ffi.new("Olaf_Fingerprint[]", [[10, 3, 0.5, 20, 7, 1.0, 30, 9, 2.0]] * 3)
view = ffi.new("Olaf_Fingerprints *", [prints, 3])
lib.olaf_fp_db_writer_store(writer, view)
lib.olaf_fp_db_writer_discard(writer)
writer = lib.olaf_fp_db_writer_new(db, 1002)
view.fingerprintIndex = 2
lib.olaf_fp_db_writer_delete(writer, view)
lib.olaf_fp_db_writer_destroy(writer, False)
lib.olaf_db_destroy(db)

# CSV cache imports into a fresh index.
caches = {
    "full": "fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3\n123, 4, 5, 0.5, 6, 7, 1e-3, 8, 9, 2\n456,10,11,1.5,12,13,0.25,14,15,3\n",
    "short": "fp_hash, t1\n77, 1\r\n88, 2\n",
    "truncated": "fp_hash, t1\n77, 1\n88, 2",
    "bad header": "hash, t1\n77, 1\n",
    "big time": "fp_hash, t1\n77, 4294967296\n",
    "letters": "fp_hash, t1\n77, x\n",
    "trailing": "fp_hash, t1\n77, 1, 5\n",
    "extra row": "fp_hash, t1\n77, 1\n88, 2\n99, 3\n",
}
second_folder = os.path.join(work, "imports")
os.makedirs(second_folder)
db = lib.olaf_db_new(second_folder.encode(), False)
for i, (name, text) in enumerate(caches.items()):
    path = os.path.join(work, name.replace(" ", "_") + ".csv")
    with open(path, "w", newline="") as f:
        f.write(text)
    out("import", name, lib.olaf_db_import(db, path.encode(), 500 + i, 2))
out("import missing", lib.olaf_db_import(db, b"/nonexistent.csv", 1, 1), lib.olaf_db_import(ffi.NULL, b"x", 1, 1))
lib.olaf_db_destroy(db)
db = lib.olaf_db_new(second_folder.encode(), True)
out("import into readonly", lib.olaf_db_import(db, os.path.join(work, "short.csv").encode(), 1, 2))
sys.stdout.flush()
lib.olaf_db_stats(db, True)
lib.olaf_db_destroy(db)
db = lib.olaf_db_new(cfolder, True)
sys.stdout.flush()
lib.olaf_db_stats(db, False)
lib.olaf_db_destroy(db)

for text in (b"", b"0", b"012", b"4294967295", b"4294967296", b"1051039", b"n\xc3\xa9v\xc3\xa9.mp3", b"a" * 600):
    out("id", text[:20], lib.olaf_db_identifier_id(text, len(text)), lib.olaf_db_string_hash(text, len(text)))
sys.stdout.flush()
# Last: a missing index folder makes the C library exit with status -42.
lib.olaf_db_new(os.path.join(work, "missing").encode(), True)
out("not reached")
