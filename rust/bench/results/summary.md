# Olaf: C (olaf_c) vs Rust (olaf_rs)

Corpus: 16 tracks, 12 min 9 s of audio (librosa/data examples, 16 kHz mono f32).
Rust binary: default release build.
Machine: Intel(R) Xeon(R) Processor, 4 cores. cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0. rustc 1.97.0 (2d8144b78 2026-07-07).

Wall time in ms, mean ± standard deviation. Ratio is Rust / C: below 1 means Rust is faster.

| workload | C ms | Rust ms | ratio | C peak RSS MiB | Rust peak RSS MiB | runs |
|---|---:|---:|---:|---:|---:|---:|
| print | 339.9 ± 5.4 | 217.3 ± 1.8 | 0.639x | 3.3 | 3.3 | 20 |
| print-parallel | 339.3 ± 2.5 | 61.4 ± 3.6 | 0.181x | 3.2 | 4.9 | 20 |
| store | 332.7 ± 2.1 | 220.7 ± 2.9 | 0.663x | 3.5 | 3.6 | 20 |
| store-parallel | 331.4 ± 2.3 | 63.5 ± 2.5 | 0.192x | 3.4 | 4.7 | 20 |
| query-batch | 109.0 ± 0.8 | 72.3 ± 0.8 | 0.664x | 3.2 | 3.7 | 20 |
| query-batch-parallel | 111.2 ± 6.7 | 20.9 ± 0.2 | 0.188x | 3.2 | 4.7 | 20 |
| query-single | 11.4 ± 0.4 | 8.3 ± 0.3 | 0.724x | 3.5 | 3.8 | 200 |
| stats | 1.8 ± 0.1 | 2.0 ± 0.1 | 1.099x | 3.6 | 3.7 | 200 |

| binary | C | Rust |
|---|---:|---:|
| size as built | 261 KiB | 703 KiB |
| size stripped | 230 KiB | 592 KiB |

Workloads:

- **print**: Extract fingerprints of every track, no index (`print`, 1 process; Rust with `--threads 1`)
- **print-parallel**: Same, with Rust on all cores (its default); C has no parallel mode
- **store**: Build a fresh index of every track (`store`, 1 process; Rust with `--threads 1`)
- **store-parallel**: Same, with Rust fingerprinting files on all cores (its default); C has no parallel mode
- **query-batch**: Query 16 excerpts of 20 s against the index (`query`, 1 process; Rust with `--threads 1`)
- **query-batch-parallel**: Same, with Rust on all cores (its default)
- **query-single**: Query one 20 s excerpt (`query`, startup + LMDB open dominate)
- **stats**: Index statistics (`stats`, startup + LMDB scan)
