# Olaf in Rust against the original

The Rust port of Olaf gives the same answers as upstream's C and Zig, byte for byte. Its fingerprinting engine needs 32% less time than C on one core and indexes 4.8× faster on four. The desktop CLI, which spends most of its time in FFmpeg, takes 0.98× upstream's time on one thread and indexes 1.8× faster on four. The Gabor presets are a few percent slower.

Before every timing, both programs ran on the same input and their output was compared: query results, index statistics, fingerprints and every browser match. No run differed, so every number below compares two programs that do exactly the same work.

Made by `rust/bench/full/full_bench.sh`; regenerate the figures with `make_report.py`.

Intel(R) Xeon(R) Processor @ 2.30GHz, 4 cores. cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0; rustc 1.97.0 (2d8144b78 2026-07-07); zig 0.17.1; node v22.23.5. Corpus: 16 tracks, 12 min 9 s (librosa/data examples). Commit 9008d45, 2026-12-18.

## On one core, the Rust engine takes 0.68× C's time and the CLI 0.98× upstream's; Gabor and the browser module take up to 1.10×

![On one core, the Rust engine takes 0.68× C's time and the CLI 0.98× upstream's; Gabor and the browser module take up to 1.10×](1-like-for-like.svg)

Each bar is Rust's median wall time divided by the original's (olaf_c, the Zig CLI, or the C olaf.wasm). Both programs printed the same results before timing.

<details><summary>Numbers</summary>

- Fingerprint 12 min of audio · original 347 ms · Rust 235 ms · 0.68×
- Index 12 min of audio · original 335 ms · Rust 240 ms · 0.72×
- Query 16 excerpts · original 109 ms · Rust 78 ms · 0.72×
- Query 1 excerpt · original 12 ms · Rust 9 ms · 0.74×
- Index statistics · original 2 ms · Rust 2 ms · 1.09×
- Decode and index 16 tracks · original 1.24 s · Rust 1.21 s · 0.98×
- Decode and query 16 excerpts · original 397 ms · Rust 388 ms · 0.98×
- Query 1 excerpt · original 38 ms · Rust 37 ms · 0.98×
- Index statistics · original 2 ms · Rust 2 ms · 1.02×
- gabor-pair: index · original 857 ms · Rust 919 ms · 1.07×
- gabor-triplet: index · original 869 ms · Rust 917 ms · 1.06×
- robust: index · original 1.33 s · Rust 1.38 s · 1.04×
- robust: query 16 excerpts · original 503 ms · Rust 527 ms · 1.05×
- Match 12 min of audio live · original 405 ms · Rust 445 ms · 1.10×

</details>

## With all 4 cores, Rust indexes the corpus 4.8× faster than C

![With all 4 cores, Rust indexes the corpus 4.8× faster than C](2-all-cores.svg)

Median wall time, shorter is faster. Same results with any thread count.

<details><summary>Numbers</summary>

- Index 12 min of audio (engine) · C, 1 core 335 ms · Rust, 1 thread 240 ms · Rust, 4 threads 70 ms
- Query 16 excerpts (engine) · C, 1 core 109 ms · Rust, 1 thread 78 ms · Rust, 4 threads 23 ms
- Decode and index 16 Ogg tracks (CLI) · Zig, 4 threads 619 ms · Rust, 4 threads 337 ms
- Decode and query 16 excerpts (CLI) · Zig, 4 threads 181 ms · Rust, 4 threads 118 ms

</details>

## From 12 minutes to 4 hours of audio the lead holds: at 4 hours Rust indexes in 4.77 s on one core and 1.24 s on four, C in 6.80 s

![From 12 minutes to 4 hours of audio the lead holds: at 4 hours Rust indexes in 4.77 s on one core and 1.24 s on four, C in 6.80 s](3-scaling.svg)

The collection is the corpus plus resampled copies (tempo and pitch shifted a few percent, so each copy fingerprints as a new recording), up to 4.1 hours. Both programs built identical indexes.

<details><summary>Numbers</summary>

- 0.20 h · C store 333 ms · Rust, 1 thread store 242 ms · Rust, 4 threads store 74 ms · C query 111 ms · Rust, 1 thread query 76 ms · Rust, 4 threads query 24 ms
- 1.01 h · C store 1.69 s · Rust, 1 thread store 1.18 s · Rust, 4 threads store 304 ms · C query 112 ms · Rust, 1 thread query 80 ms · Rust, 4 threads query 24 ms
- 2.07 h · C store 3.30 s · Rust, 1 thread store 2.39 s · Rust, 4 threads store 613 ms · C query 113 ms · Rust, 1 thread query 79 ms · Rust, 4 threads query 23 ms
- 4.12 h · C store 6.80 s · Rust, 1 thread store 4.77 s · Rust, 4 threads store 1.24 s · C query 111 ms · Rust, 1 thread query 81 ms · Rust, 4 threads query 24 ms

</details>

## The two big gaps were not Rust: a C compiler and a missing SIMD unit

![The two big gaps were not Rust: a C compiler and a missing SIMD unit](4-slow-spots.svg)

Median wall time; the multiple is against the original (first bar). Outputs identical in every build.

<details><summary>Numbers</summary>

- Desktop CLI: decode and index 16 Ogg tracks, 1 thread · Zig (FFmpeg built by Zig's clang) 1.21 s · Rust, FFmpeg built by gcc 1.46 s · Rust, FFmpeg built by Zig's clang 1.17 s
- Browser module: match 12 min of audio in node · C olaf.wasm 405 ms · Rust, before the fix 766 ms · Rust, after the fix 445 ms

</details>

## The price is size in the small builds (2.7× the engine binary, 2.5× the browser module); memory is the same

![The price is size in the small builds (2.7× the engine binary, 2.5× the browser module); memory is the same](5-price.svg)

Sizes after strip; the CLI sizes include the same statically linked FFmpeg. Memory is hyperfine's peak resident set.

<details><summary>Numbers</summary>

- Engine CLI (olaf_c / olaf_rs) · original 230 KiB · Rust 619 KiB
- Desktop CLI with FFmpeg (olaf) · original 6,571 KiB · Rust 5,837 KiB
- Browser module (olaf.wasm) · original 69 KiB · Rust 173 KiB
- Index 12 min (engine) · original 3.3 MiB · Rust 3.6 MiB
- Index 16 Ogg tracks (CLI) · original 10.5 MiB · Rust 11.4 MiB

</details>

## What to do next

The Gabor presets' few percent and the bigger small binaries are the open costs of the port. Both fixes in figure 4 came from this benchmark, so run it again after changes that touch speed.
