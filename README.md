# olaf-rs

A Rust port of [Olaf](https://github.com/JorenSix/Olaf) (Overly Lightweight Acoustic Fingerprinting) by Joren Six.

Olaf identifies recordings from short audio excerpts. This repository is an
**experiment**. It rewrites all of Olaf in Rust: the C core and its small
command line tool `olaf_c`, the desktop CLI (with its REST server, load
balancer, web pages and terminal browser), the Gabor backend, the browser
modules, the ESP32 firmware, the C library behind the Python wrapper, and
the Docker image and portable `olaf.com`. An AI coding agent, Claude Code,
did the rewrite, with
[rust-anything](https://github.com/erkamyaman/rust-anything) and recordings
of the original builds as the behavioural safety net. Then the repository
measures what the rewrite changes. The aim is a port that behaves byte for
byte like the original, plus an honest before/after benchmark. See
[How this was built](#how-this-was-built).

For documentation of Olaf itself and the paper, go to the
[original project](https://github.com/JorenSix/Olaf). Releases of this port
(the portable `olaf.com` and the browser modules) are on the
[releases page](https://github.com/CasHil/olaf-rs/releases). What is ported
and how each part is checked is listed in [rust/PARITY.md](rust/PARITY.md).

## How this differs from Olaf

| | Olaf | olaf-rs |
|---|---|---|
| Fingerprinting core | C | Rust ([`rust/olaf`](rust/olaf)) |
| Command line | Zig desktop CLI (`olaf`) that decodes any audio, plus the minimal C tool `olaf_c` | `olaf` in Rust ([`rust/cli`](rust/cli)): every command, preset, config setting and output format of the desktop CLI, decoding with the same vendored FFmpeg, the REST server (http and https), load balancer and web pages, and the terminal browser. `olaf_rs`, a drop-in for `olaf_c`: raw 16 kHz mono f32 input, same commands, same output |
| Gabor backend (`gabor-pair`, `gabor-triplet`, `robust` presets) | C, with the vendored gbr | Rust, gbr translated too |
| Index | LMDB | The same vendored LMDB (C), compiled from Rust's build script. Index files work with both. |
| Threads | One | `store`, `query` and `print` use all cores (`--threads N`) |
| Browser (WASM) | `olaf.wasm` and the offline inspector, from C | The same exports from Rust ([`rust/wasm`](rust/wasm), [`rust/wasm-inspector`](rust/wasm-inspector)), so upstream's pages and tests run unchanged |
| ESP32 | Arduino sketches (matcher, Wi-Fi microphone) | `esp-hal` firmware ([`rust/esp32`](rust/esp32)) for ESP32 and ESP32-C3; the classic ESP32 and Wi-Fi builds still need a test on a real board |
| Python wrapper | `libolaf.so` from C | `libolaf.so` from Rust ([`rust/olaf-ffi`](rust/olaf-ffi)); the wrapper runs unchanged |
| Packaging | Docker image, portable `olaf.com` (Cosmopolitan) | The same image layout ([`rust/docker`](rust/docker)) and `olaf.com` with upstream's launcher around native Rust builds ([`rust/ape`](rust/ape)) |

The original C, Zig, WASM and ESP32 code is still in the tree (`src/`,
`targets/`). The benchmark builds the C tool from it to compare against. The
original README is kept in [README.upstream.md](README.upstream.md).

## How this was built

The Rust code, tests, benchmark scripts and documentation in `rust/` were
written by [Claude Code](https://www.anthropic.com/claude-code), Anthropic's AI
coding agent (model Claude Opus 5.5), in one working session on 18 December
2026. The
repository owner chose the scope and the next steps and decided what to
merge. The agent:

1. Read the C sources and translated them to Rust, module by module.
2. Recorded the C tool's behaviour with rust-anything (`app record`), giving
   63 cases of stdout, stderr and exit codes. It replayed them against every
   Rust build (`app replay`). rust-anything checked the port; it did not
   generate the Rust code.
3. Compared the two tools on full recordings and edge-case inputs after
   every change, and kept only changes that left the output byte-identical.
4. Profiled with callgrind and timed with hyperfine to find and measure each
   speedup.
5. Widened the port to the rest of Olaf in eight phases (see
   [rust/PARITY.md](rust/PARITY.md)). For each, it built the original (C,
   Zig, WASM, Docker, `olaf.com`), recorded what it does, and replayed those
   recordings against the Rust build in CI.

The correctness evidence is the automated comparison described below, not a
line-by-line human review. Treat olaf-rs as an experiment and a case study,
not as a maintained replacement for Olaf. Bugs found here are bugs in the
port, not in Olaf.

## Benchmark

16 recordings (12 min 9 s of audio from [librosa/data](https://github.com/librosa/data)),
4-core x86-64 VM, 20 runs each, wall time. C is `olaf_c` from `src/`; Rust is
`olaf_rs`, default release build.

| workload | C | Rust, 1 thread | Rust, 4 threads |
|---|---:|---:|---:|
| fingerprint every recording (`print`) | 340 ms | 217 ms (0.64x) | 61 ms (0.18x) |
| build the index (`store`) | 333 ms | 221 ms (0.66x) | 64 ms (0.19x) |
| 16 queries of 20 s (`query`) | 109 ms | 72 ms (0.66x) | 21 ms (0.19x) |
| one query, new process | 11.4 ms | 8.3 ms | |
| index statistics (`stats`) | 1.8 ms | 2.0 ms | |
| peak memory | 3.3 MiB | 3.3 to 3.8 MiB | up to 4.9 MiB |
| binary, stripped | 230 KiB | 592 KiB | |

An opt-in build for AVX2 CPUs with profile-guided optimization
(`rust/olaf/build_tuned.sh --avx2 --pgo`) is another 5 to 10% faster. Full
numbers, including standard deviations, are in
[rust/bench/results](rust/bench/results/summary.md) and
[rust/bench/results-tuned](rust/bench/results-tuned/summary.md).

### How it got there

1. **Straight port: 1.46x slower than C,** and not byte-identical. The first
   version used a Rust FFT crate, so the last bits of magnitudes differed.
2. **PFFFT ported exactly**, including its SSE lane layout. Output became
   byte-identical, at 1.3x slower.
3. **Hot loops tuned** (FFT kernels, max filter): on par with C, within 1%.
4. **Parallel `store`**: about 3.4x faster than C on 4 cores. Workers
   fingerprint; one thread writes the index in argument order.
5. **Vectorized peak detection**: a branch-free peak mask and order-free
   max-filter tables, with a fallback to the original code for NaN and -0.
   About a third faster than C on one core.
6. **Parallel `query` and `print`**, fewer copies per frame.

Rust was not faster by itself. A faithful port of well-optimized C landed
at the same speed. The gains came from changes the port made easier: safe
multi-threading, and restructuring loops so the compiler can vectorize them.
Through every step the output stayed byte-identical.

The Rust binary is bigger because it statically links Rust's standard
library (about 260 KiB, mostly panic backtrace and formatting support). The C
tool uses the system's shared C library.

### Reproduce

```bash
cd rust/olaf && cargo build --release && cd ../..
rust/bench/fetch_corpus.sh     # needs git and ffmpeg
rust/bench/bench.sh 20         # needs hyperfine; builds olaf_c too
```

## How equivalence is checked

- **rust-anything replay.** The C tool was recorded on 63 cases: every
  command, argument errors, missing and empty files, unicode and long paths,
  stdin streaming, deletes. `olaf_rs` must reproduce their stdout, stderr and
  exit codes:
  `rust-anything app replay . --build "sh rust/olaf_session.sh rust/olaf/target/release/olaf_rs"`
- **Full recordings.** `rust/bench/bench.sh` refuses to time anything unless
  `print`, `store`, `query` and `stats` give identical output.
- **Edge cases.** `rust/bench/edge_check.sh` compares both tools on 24 inputs:
  silence, -0, noise, huge, overflowing, tiny and denormal levels, NaN and ±Inf
  samples, very short and odd-length files.
- **Index compatibility.** An index built by either tool is queried by the
  other.
- **Desktop CLI.** `rust/bench/record_cli_cases.sh` records upstream's Zig
  `olaf` on 77 sessions (every command and output format, `print`, configs
  and all five presets, decoding errors, stdin, threads) and `cargo test` in
  `rust/cli` replays them against the Rust `olaf`. The same is done for 12
  REST sessions (`rust/rest-cases`) and 15 terminal sessions in a
  pseudo-terminal (`rust/tui-cases`).
- **Upstream's own tests.** `rust/ci/upstream_tests.sh` runs upstream's Zig
  test suite with its 68 functional tests pointed at the Rust `olaf`, over
  the Panako test dataset.
- **The other targets.** The browser modules, the Gabor backend, the ESP32
  audio path, `libolaf.so`, the Docker image and `olaf.com` are each compared
  with the original build; [rust/PARITY.md](rust/PARITY.md) lists how.

More detail on the port is in [rust/README.md](rust/README.md).

## Usage

The desktop CLI is a drop-in for upstream's `olaf`. Download `olaf.com`
from the [releases page](https://github.com/CasHil/olaf-rs/releases) (it
runs on Linux, macOS, Windows and the BSDs), or build it:

```bash
git clone --recurse-submodules https://github.com/CasHil/olaf-rs && cd olaf-rs
cd rust/cli && cargo build --release
target/release/olaf store song.mp3
target/release/olaf query clip.mp3
target/release/olaf help
```

`olaf_rs`, the drop-in for the minimal C tool, reads raw audio:

```bash
cd rust/olaf && cargo build --release
ffmpeg -i song.mp3 -ac 1 -ar 16000 -f f32le song.raw
target/release/olaf_rs store song.raw song.mp3
ffmpeg -i clip.mp3 -ac 1 -ar 16000 -f f32le clip.raw
target/release/olaf_rs query clip.raw clip.mp3
```

The index lives in `~/.olaf/db/`. Other commands: `print`, `delete`,
`stats`, `has`, `name_to_id` and `store_cached`.

## Credits

**Olaf** was designed and written by [Joren Six](https://github.com/JorenSix)
at IPEM, Ghent University, with contributions from
[the Olaf contributors](https://github.com/JorenSix/Olaf/graphs/contributors).
The algorithms here are theirs: the spectral front end, peak extraction,
fingerprint design, matching and index layout. The port translates them to
Rust and adds multi-threading and restructured loops, but it computes exactly
the same results. If you use Olaf in research, cite the
original:

> Joren Six. *Olaf: a lightweight, portable audio search system.*
> Journal of Open Source Software
> ([paper](https://joss.theoj.org/papers/f5b4572fd51939c2ab8363e561bdb2b7)).

Citation metadata is in [CITATION.cff](CITATION.cff).

**The Rust port** uses ported or vendored code from:

- [PFFFT](https://github.com/bungee-audio-stretch/pffft) by Julien Pommier,
  based on FFTPACK by Paul N. Swarztrauber (NCAR/UCAR). It is under the
  FFTPACK license, a BSD-style license. `rust/olaf/src/pffft.rs` is a
  translation of it and carries its full copyright and license notice.
- [C Algorithms](https://github.com/fragglet/c-algorithms) by Simon Howard,
  under the ISC license. `rust/olaf/src/hash_table.rs` follows its hash table
  and carries its notice.
- [LMDB](https://symas.com/lmdb/) by Howard Chu and Symas Corporation, under
  the OpenLDAP Public License. It is used unchanged as vendored C, with its
  [license](src/vendored/lmdb/LMDB-LICENSE) and
  [copyright](src/vendored/lmdb/LMDB-COPYRIGHT) files.
- [gbr](src/vendored/gbr/UPSTREAM.md), Joren Six's C port of the
  [Gaborator](https://gaborator.com/) by Andreas Gustafsson, under the AGPL,
  version 3 only. `rust/olaf/src/gbr.rs` and `rust/olaf/src/gbr/` translate
  it and carry its notice ([LICENSE](src/vendored/gbr/LICENSE),
  [NOTICE](src/vendored/gbr/NOTICE)).

The test clips in `rust/fixtures/` and the benchmark corpus come from
[librosa/data](https://github.com/librosa/data). Their licenses are listed in
[rust/fixtures/ATTRIBUTION.md](rust/fixtures/ATTRIBUTION.md).

The original project's other third-party components (FFmpeg,
libsamplerate-js) are credited in [README.upstream.md](README.upstream.md).

## License

olaf-rs is available under the
[GNU Affero General Public License, version 3 or later](LICENSE), the same
license as Olaf. That is the most permissive choice open to it. The Rust code
is a translation of Olaf's AGPL-licensed C, so it is a derivative work and
must stay under the AGPL. A more permissive license would need permission
from Olaf's copyright holder, Joren Six.

It is a modified version of Olaf. The Rust port in `rust/` was added in
December 2026, and the rest of the tree is Olaf as of upstream commit
`a2238e7`. Each Rust source file carries the AGPL notice with Joren Six's
copyright.

| Part | License |
|---|---|
| Everything derived from Olaf, including the Rust port in `rust/olaf/` | AGPL-3.0-or-later |
| `rust/olaf/src/pffft.rs`, translated from PFFFT | FFTPACK license (BSD-style), notice kept in the file. As part of the program it is distributed under the AGPL too. |
| `rust/olaf/src/hash_table.rs`, following C Algorithms | ISC, notice kept in the file. Also distributed under the AGPL as part of the program. |
| `rust/olaf/src/gbr.rs` and `rust/olaf/src/gbr/`, translated from gbr (the Gaborator) | AGPL-3.0-only, as gbr is. A build with them is distributed under AGPL version 3. |
| `src/vendored/lmdb/` | OpenLDAP Public License, unchanged |
| `targets/cli/vendored/ffmpeg/` (FFmpeg n9.1, a submodule), linked into `rust/cli` | LGPL-2.1-or-later, unchanged |
| Benchmark and test scripts (`rust/bench/*.sh`, `rust/bench/*.py`, `rust/olaf_session.sh`, `rust/cli/cli_session.sh`) | Contain no Olaf code. Available under the [MIT license](rust/bench/LICENSE-MIT) as well as the AGPL. |
| Test clips in `rust/fixtures/` | CC BY 3.0, CC BY 4.0 or public domain, see [ATTRIBUTION.md](rust/fixtures/ATTRIBUTION.md) |

Other third-party components of the original tree keep their own licenses, as
listed in [README.upstream.md](README.upstream.md).

## Patent advisory

Please be aware of the patents US7627477 B2 and US6990453, and perhaps
others. They describe techniques used in algorithms implemented within Olaf
and this port. These patents limit the use of Olaf under various conditions
and in several regions. If you are in doubt about these restrictions, consult
your intellectual property rights specialist. If these restrictions apply,
please **respect the patent holders' rights**.
