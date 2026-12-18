# Olaf: C (olaf_c) vs Rust (olaf_rs)

Corpus: 16 tracks, 12 min 9 s of audio (librosa/data examples, 16 kHz mono f32).
Machine: Intel(R) Xeon(R) Processor. cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0. rustc 1.97.0 (2d8144b78 2026-07-07).

Wall time in ms, mean ± standard deviation. Ratio is Rust / C: below 1 means Rust is faster.

| workload | C ms | Rust ms | ratio | C peak RSS MiB | Rust peak RSS MiB | runs |
|---|---:|---:|---:|---:|---:|---:|
| print | 340.7 ± 2.7 | 338.4 ± 5.8 | 0.993x | 3.2 | 3.2 | 20 |
| store | 334.2 ± 3.8 | 337.7 ± 3.6 | 1.010x | 3.2 | 3.5 | 20 |
| query-batch | 110.1 ± 1.5 | 111.2 ± 1.8 | 1.010x | 3.2 | 3.5 | 20 |
| query-single | 11.8 ± 0.4 | 12.0 ± 0.6 | 1.022x | 3.5 | 3.7 | 200 |
| stats | 1.9 ± 0.2 | 2.0 ± 0.2 | 1.065x | 3.6 | 3.7 | 200 |

| binary | C | Rust |
|---|---:|---:|
| size as built | 261 KiB | 579 KiB |
| size stripped | 230 KiB | 487 KiB |

Workloads:

- **print**: Extract fingerprints of every track, no index (`print`, 1 process)
- **store**: Build a fresh index of every track (`store`, 1 process)
- **query-batch**: Query 16 excerpts of 20 s against the index (`query`, 1 process)
- **query-single**: Query one 20 s excerpt (`query`, startup + LMDB open dominate)
- **stats**: Index statistics (`stats`, startup + LMDB scan)
