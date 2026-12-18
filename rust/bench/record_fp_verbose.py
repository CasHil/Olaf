"""Record rust/fixtures/fp-extractor-verbose.txt from the C library.

The stand-alone C fingerprint extractor (olaf_fp_extractor_new) prints each
pass when config->verbose is set and warns once when its buffer is full. The
Rust core's unit test in fp_extractor.rs compares its output with this file.
Run from targets/python-wrapper after `make lib` and `uv sync`:

    uv run python ../../rust/bench/record_fp_verbose.py 2> ../../rust/fixtures/fp-extractor-verbose.txt
"""
import sys

from olaf_cffi import ffi, lib

pts = [(100,10,1.5),(140,12,2.25),(90,14,0.75),(120,15,3.0),(200,20,1.0),(160,22,0.5),(110,30,2.0),(150,31,1.25)]
def run(preset, maxfp, label):
    c = getattr(lib, "olaf_config_"+preset)()
    c.verbose = True
    c.maxFingerprints = maxfp
    fp = lib.olaf_fp_extractor_new(c)
    buf = ffi.new("Olaf_Event_Point[]", [[f,t,m,0] for f,t,m in pts])
    eps = ffi.new("Olaf_Event_Points *", [buf, len(pts)])
    sys.stderr.write(f"=== {label}\n"); sys.stderr.flush()
    out = lib.olaf_fp_extractor_extract(fp, eps, 60)
    first = out.fingerprintIndex
    out2 = lib.olaf_fp_extractor_extract(fp, eps, 80)
    print(label, first, out2.fingerprintIndex, lib.olaf_fp_extractor_total(fp), eps.eventPointIndex,
          [(buf[i].frequencyBin, buf[i].timeIndex, buf[i].usages) for i in range(eps.eventPointIndex)],
          [lib.olaf_fp_extractor_hash(out2.fingerprints[i]) for i in range(out2.fingerprintIndex)])
run("esp_32", 3, "pairs")
run("default", 2, "triplets")
