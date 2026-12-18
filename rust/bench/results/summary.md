# Olaf: C (olaf_c) vs Rust (olaf_rs)

Corpus: 16 tracks, 12 min 9 s of audio (librosa/data examples, 16 kHz mono f32).
Machine: Intel(R) Xeon(R) Processor, 4 cores. cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0. rustc 1.97.0 (2d8144b78 2026-07-07).

Wall time in ms, mean ± standard deviation. Ratio is Rust / C: below 1 means Rust is faster.

| workload | C ms | Rust ms | ratio | C peak RSS MiB | Rust peak RSS MiB | runs |
|---|---:|---:|---:|---:|---:|---:|
| print | 338.6 ± 2.2 | 339.7 ± 2.2 | 1.003x | 3.3 | 3.3 | 20 |
| store | 334.4 ± 3.9 | 343.3 ± 5.3 | 1.027x | 3.2 | 3.6 | 20 |
| store-parallel | 336.3 ± 3.9 | 100.1 ± 1.7 | 0.298x | 3.3 | 4.6 | 20 |
| query-batch | 111.1 ± 1.8 | 114.2 ± 1.2 | 1.028x | 3.4 | 3.7 | 20 |
| query-single | 12.1 ± 0.3 | 12.5 ± 0.3 | 1.032x | 3.5 | 3.8 | 200 |
| stats | 1.9 ± 0.2 | 2.2 ± 0.5 | 1.160x | 3.5 | 3.6 | 200 |

| binary | C | Rust |
|---|---:|---:|
| size as built | 261 KiB | 696 KiB |
| size stripped | 230 KiB | 585 KiB |

Workloads:

- **print**: Extract fingerprints of every track, no index (`print`, 1 process)
- **store**: Build a fresh index of every track (`store`, 1 process; Rust with `--threads 1`)
- **store-parallel**: Same, with Rust fingerprinting files on all cores (its default); C has no parallel mode
- **query-batch**: Query 16 excerpts of 20 s against the index (`query`, 1 process)
- **query-single**: Query one 20 s excerpt (`query`, startup + LMDB open dominate)
- **stats**: Index statistics (`stats`, startup + LMDB scan)
