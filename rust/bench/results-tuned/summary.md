# Olaf: C (olaf_c) vs Rust (olaf_rs)

Corpus: 16 tracks, 12 min 9 s of audio (librosa/data examples, 16 kHz mono f32).
Rust binary: build_tuned.sh --avx2 --pgo.
Machine: Intel(R) Xeon(R) Processor, 4 cores. cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0. rustc 1.97.0 (2d8144b78 2026-07-07).

Wall time in ms, mean ± standard deviation. Ratio is Rust / C: below 1 means Rust is faster.

| workload | C ms | Rust ms | ratio | C peak RSS MiB | Rust peak RSS MiB | runs |
|---|---:|---:|---:|---:|---:|---:|
| print | 338.9 ± 1.9 | 198.1 ± 5.1 | 0.585x | 3.1 | 3.1 | 20 |
| print-parallel | 337.6 ± 2.1 | 56.1 ± 1.7 | 0.166x | 3.1 | 5.0 | 20 |
| store | 333.6 ± 4.7 | 202.0 ± 3.0 | 0.605x | 3.2 | 3.6 | 20 |
| store-parallel | 333.3 ± 3.0 | 69.6 ± 3.4 | 0.209x | 3.4 | 4.7 | 20 |
| query-batch | 111.7 ± 3.9 | 66.4 ± 1.9 | 0.594x | 3.3 | 3.6 | 20 |
| query-batch-parallel | 109.2 ± 1.2 | 19.6 ± 0.5 | 0.179x | 3.2 | 4.6 | 20 |
| query-single | 11.4 ± 0.5 | 7.6 ± 0.4 | 0.670x | 3.4 | 3.8 | 200 |
| stats | 1.8 ± 0.1 | 2.0 ± 0.1 | 1.129x | 3.5 | 3.6 | 200 |

| binary | C | Rust |
|---|---:|---:|
| size as built | 261 KiB | 700 KiB |
| size stripped | 230 KiB | 591 KiB |

Workloads:

- **print**: Extract fingerprints of every track, no index (`print`, 1 process; Rust with `--threads 1`)
- **print-parallel**: Same, with Rust on all cores (its default); C has no parallel mode
- **store**: Build a fresh index of every track (`store`, 1 process; Rust with `--threads 1`)
- **store-parallel**: Same, with Rust fingerprinting files on all cores (its default); C has no parallel mode
- **query-batch**: Query 16 excerpts of 20 s against the index (`query`, 1 process; Rust with `--threads 1`)
- **query-batch-parallel**: Same, with Rust on all cores (its default)
- **query-single**: Query one 20 s excerpt (`query`, startup + LMDB open dominate)
- **stats**: Index statistics (`stats`, startup + LMDB scan)
