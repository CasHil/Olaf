#!/bin/sh
# Opt-in faster builds of olaf_rs. Output stays byte-identical to the
# default build.
#
#   rust/olaf/build_tuned.sh [--avx2] [--pgo]
#
#   --avx2  Compile for x86-64-v3 (AVX2, FMA, BMI2; Intel Haswell / AMD
#           Excavator and newer). About 7% faster. The binary will not start
#           on older CPUs, which is why this is not the default.
#   --pgo   Profile-guided optimization: build an instrumented binary, run it
#           on the benchmark corpus (rust/bench/fetch_corpus.sh), rebuild with
#           the profile. About 2% faster. Needs `rustup component add
#           llvm-tools`.
#
# The result is target/tuned/release/olaf_rs.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
flags=""
pgo=false
for arg in "$@"; do
  case $arg in
    --avx2) flags="$flags -C target-cpu=x86-64-v3" ;;
    --pgo) pgo=true ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done
cd "$here"
if $pgo; then
  corpus="$here/../bench/corpus/raw"
  ls "$corpus"/*.raw >/dev/null 2>&1 || { echo "Run rust/bench/fetch_corpus.sh first." >&2; exit 1; }
  profdata=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/llvm-profdata 2>/dev/null | head -1)
  [ -n "$profdata" ] || { echo "Needs: rustup component add llvm-tools" >&2; exit 1; }
  prof=$(mktemp -d)
  trap 'rm -rf "$prof"' EXIT
  RUSTFLAGS="$flags -C profile-generate=$prof/raw" cargo build --release --quiet --target-dir target/pgo-gen
  set --
  for f in "$corpus"/*.raw; do set -- "$@" "$f" "$(basename "$f" .raw).ogg"; done
  mkdir -p "$prof/home/.olaf/db"
  bin=target/pgo-gen/release/olaf_rs
  for cmd in store query print; do
    HOME="$prof/home" "$bin" "$cmd" --threads 1 "$@" >/dev/null 2>&1
  done
  "$profdata" merge -o "$prof/merged.profdata" "$prof"/raw/*.profraw
  flags="$flags -C profile-use=$prof/merged.profdata"
fi
RUSTFLAGS="$flags" cargo build --release --quiet --target-dir target/tuned
echo "built $here/target/tuned/release/olaf_rs"
