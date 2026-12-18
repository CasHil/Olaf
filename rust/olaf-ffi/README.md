# libolaf.so in Rust

Upstream Olaf's `make lib` builds the C core as a shared library,
`bin/libolaf.so`. The Python wrapper (`targets/python-wrapper`) compiles a
CFFI extension against the C headers and links that library. This crate builds
a `libolaf.so` from the Rust port instead. It exports the same 63 functions,
with the same structures and the same ownership rules, so the extension loads
it without being rebuilt and the wrapper runs unchanged.

```
cargo build --release
cp target/release/libolaf.so ../../bin/libolaf.so
cd ../../targets/python-wrapper
uv sync --locked
uv run --locked python ../../support/test/python_wrapper_smoke.py
```

The 63 functions are everything declared in the nine headers the wrapper's
`build_cffi.py` parses (`olaf_config.h`, `olaf_resource_meta_data.h`,
`olaf_ep_extractor.h`, `olaf_fp_extractor.h`, `olaf_features.h`, `olaf_db.h`,
`olaf_fp_matcher.h`, `olaf_fp_db_writer.h`, `olaf_fft.h`). In CFFI's API mode
the extension references every declared function, so all of them must exist
even though `olaf.py` calls fewer.

| C | Rust |
|---|---|
| `olaf_config.c`, `olaf_config_internal.h` | `config.rs` |
| `olaf_fft.c` | `fft.rs` |
| `olaf_ep_extractor.c`, `olaf_fp_extractor.c` (stand-alone use) | `extractors.rs` |
| `olaf_features.c` | `features.rs` |
| `olaf_db.c` | `db.rs` |
| `olaf_fp_matcher.c` | `matcher.rs` |
| `olaf_fp_db_writer.c` | `writer.rs` |

The signal processing is the `olaf` crate's: the FFT, peak detection,
fingerprints, hashing and matching. This crate adds the C side around it:

- **C structures.** `Olaf_Config`, event points, fingerprints, the feature
  reader, batch and totals, metadata rows and the index structs are
  `#[repr(C)]` copies of the C ones. Callers read and write their fields
  directly, as `olaf.py` does.
- **Shared buffers.** In C the peak detector and the fingerprint extractor
  share one event point buffer that callers may edit between calls; here each
  call copies that buffer in and out. The fingerprint extractor appends to its
  batch until the caller clears it, as in C.
- **The feature stream** lives in memory the caller allocates and frees, and
  C has no destroy function for it. The header with C's counters, the latest
  spectrum and the spans batches point to are in that memory; the Rust
  extractors are on the heap and are freed when the stream ends, is reset or
  is bound again. A stream abandoned before its end keeps them.
- **The index** is a full port of `olaf_db.c`, more than the `olaf_c` port
  needed: handles on the same folder share one LMDB environment (one per
  process, registered by device and inode), one writer at a time holds the
  writer lock, and extraction profiles, range scans, metadata visits,
  statistics, CSV cache imports and aborts work as in C. LMDB itself is the
  same vendored C code. Metadata rows are written with zeroed padding; C
  leaves those bytes uninitialised.
- **Output** goes through C's own `stdout` and `stderr` (`cio.rs`), so it is
  buffered and interleaved with a host's `printf` output exactly as the C
  library's is. Fatal index errors print C's message and call C's `exit(-42)`.

## Checking it

`rust/bench/python_check.sh` (needs `make`, `gcc`, `uv` and the corpus from
`rust/bench/fetch_corpus.sh`) builds both libraries and the CFFI extension,
runs `rust/bench/python_cases.py` once with each library and compares stdout,
stderr, the exit status and every record of the indexes written (dumped with
`rust/bench/lmdb_dump.c`). The cases are the wrapper's commands on the corpus
and each of the 63 functions called directly, including error paths.
