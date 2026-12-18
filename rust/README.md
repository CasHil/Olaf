# Olaf in Rust

`rust/olaf` is a Rust port of Olaf's C core and of the standalone C command line
tool `olaf_c` (`src/olaf.c`, built as `bin/olaf_core` by `make compile_core`).
The Rust binary is `olaf_rs`. It takes the same commands and arguments, prints
the same bytes, returns the same exit codes and reads and writes the same LMDB
index files. The Zig desktop CLI (`targets/cli`), the WASM and ESP32 targets
are not part of this port.

```
cd rust/olaf && cargo build --release
target/release/olaf_rs store audio.raw audio.mp3
target/release/olaf_rs query excerpt.raw excerpt.mp3
```

The one addition to the C interface is parallelism. `store`, `query` and
`print` process several recordings at once, on all cores by default.
`--threads N`, right after the command, sets the number of workers, and
`--threads 1` behaves exactly like `olaf_c`. The main thread writes each
recording's output and index entries in argument order. So stdout, stderr,
the index and the error handling are the same as a sequential run. Only the
reported CPU times differ.

For a few percent more, `rust/olaf/build_tuned.sh --avx2 --pgo` builds a
binary tuned for CPUs with AVX2, using profile-guided optimization. The
output is the same, but that binary won't start on older CPUs.

Like `olaf_c`, `olaf_rs` reads raw audio: 32-bit float, little endian, mono,
16 kHz. The index lives in `~/.olaf/db/`.

## What was ported

| C | Rust |
|---|---|
| `olaf.c` command dispatch | `main.rs` |
| `olaf_config.c` | `config.rs` |
| `olaf_reader_stream.c` | `reader.rs` |
| `olaf_spectral_frontend.c` (the default `GABOR=true` path) | `spectral.rs` |
| `vendored/pffft` (SSE) | `pffft.rs`, SSE intrinsics on x86_64 with a portable fallback (also byte-identical) |
| `olaf_max_filter_perceptual_van_herk.c` | `max_filter.rs` |
| `olaf_ep_extractor.c` | `ep_extractor.rs` |
| `olaf_fp_extractor.c` | `fp_extractor.rs` |
| `olaf_fp_matcher.c` | `matcher.rs` |
| `vendored/c-algorithms` hash table | `hash_table.rs` |
| `olaf_fp_db_writer.c`, `_cache.c`, `olaf_fp_file_writer.c` | `writers.rs` |
| `olaf_stream_processor.c`, `olaf_runner.c` | `processor.rs` |
| `olaf_db.c`, `olaf_db_id.c` | `db.rs` |

About 9.5k lines of C (everything `make compile_core` builds except LMDB)
became 4.5k lines of Rust.

**LMDB stays C.** `build.rs` compiles the vendored `mdb.c` and `midl.c` with
the `cc` crate and `db.rs` calls it through a small FFI layer. Keeping the real
LMDB is what keeps index files compatible in both directions: `olaf_rs` can
query an index built by `olaf_c` and the other way round. It is the only C
left.

### Why the output is byte-identical

Olaf's fingerprints come from comparing spectral peaks, and the CLI prints
magnitudes with two to six decimals. A different FFT changes the last bits
of those magnitudes. That flips a peak now and then and changes printed values.
So the port does not swap in a Rust FFT crate. `pffft.rs` reproduces PFFFT
operation by operation, including its 4-lane SSE layout, so every float comes
out the same. The same goes for the hash table (its iteration order decides
the order of query results), for the stable sort that glibc's `qsort` uses on
these sizes, and for glibc's `printf` rounding and `inf`/`-nan` spelling.

## How it was checked

1. **rust-anything app replay.** The C binary was recorded with
   [rust-anything](https://github.com/erkamyaman/rust-anything) 6.1.0
   (`app record`). That gave 63 cases: the 26 command examples from the README
   and 37 more in `rust/app-inputs.jsonl`. They cover every command, argument
   errors, missing and empty files, odd-length audio, unicode and very long
   paths, stdin streaming, deleting, `store_cached` and running without `HOME`.
   The recorded stdout, stderr and exit codes are in `rust/app-cases/`. The Rust
   build passes all 63:

   ```
   rust-anything app replay . --build "sh rust/olaf_session.sh rust/olaf/target/release/olaf_rs"
   ```

   `rust/olaf_session.sh` runs each case in a temporary `HOME`. It decodes the
   short clips in `rust/fixtures/` with ffmpeg first (see
   `rust/fixtures/ATTRIBUTION.md`).

2. **Full-length tracks.** `rust/bench/bench.sh` runs `print`, `store`,
   `query` and `stats` on 12 minutes of audio with both binaries and stops if
   any output differs.

3. **Edge cases.** `rust/bench/edge_check.sh` generates 24 awkward inputs
   (silence, negative zero, noise, huge, overflowing, tiny and denormal
   levels, NaN and ±Inf samples, very short files, odd lengths) and compares
   `print`, `store`, `query` and `stats` between both binaries.

4. **Cross-compatibility.** An index built by one binary was queried by the
   other, with the same results.

## Benchmark

```
rust/bench/fetch_corpus.sh   # librosa/data examples, decoded with ffmpeg
rust/bench/bench.sh 20       # needs hyperfine
```

Results from one run are in `rust/bench/results/summary.md`, with the raw
hyperfine JSON next to it. `rust/bench/results-tuned/` has the same run for
the AVX2 + PGO build (`OLAF_RS=... OLAF_RS_LABEL=... rust/bench/bench.sh`).

## Guardrails

The `Rust port` workflow (`.github/workflows/rust.yml`) runs on every pull
request that touches `rust/`, on the Rust version pinned in
`rust/olaf/rust-toolchain.toml`:

- `rustfmt --check` on every Rust file the change touches (older files get
  formatted when they are next edited) and `cargo clippy -- -D warnings`.
  Every `unsafe` block needs a `// SAFETY:` comment (`[lints]` in `Cargo.toml`).
- `rust/ci/clippy_ratchet.py`: `clippy::pedantic` findings per file and lint may
  never go up, and when they go down the baseline must be lowered with
  `--update`. Fix a new finding instead of raising the baseline.
- `cargo test`, which includes `tests/golden.rs`: all 63 cases recorded from the
  C binary, byte for byte. Needs `ffmpeg`.
- `cargo deny check` (`deny.toml`): known vulnerabilities, licences, sources.
- `cargo mutants --in-diff` on the lines the pull request changes: every
  mutant on a changed line must make a test fail.

Changes to the workflow, `deny.toml`, the `[lints]` table or
`rust/ci/` lower the bar for everything else, so only Casper merges those.
