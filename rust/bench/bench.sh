#!/bin/bash
# Before/after benchmark: C olaf_c (bin/olaf_core) against the Rust port
# (olaf_rs). Run rust/bench/fetch_corpus.sh first.
#
#   rust/bench/bench.sh [runs]
#
# Builds both binaries, checks that they give identical output on the corpus,
# then times eight workloads with hyperfine (wall time and peak memory).
# Results go to rust/bench/results/.
set -euo pipefail
runs=${1:-20}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
raw="$here/corpus/raw"
work="$here/work"
res="$here/results"
C="$root/bin/olaf_core"
R="${OLAF_RS:-$root/rust/olaf/target/release/olaf_rs}"

ls "$raw"/*.raw >/dev/null 2>&1 || { echo "No corpus. Run rust/bench/fetch_corpus.sh first." >&2; exit 1; }
command -v hyperfine >/dev/null || { echo "Needs hyperfine (cargo install hyperfine)." >&2; exit 1; }

echo "== build"
(cd "$root" && make -s compile_core >/dev/null && rm -f ./*.o)
[ -n "${OLAF_RS:-}" ] || (cd "$root/rust/olaf" && cargo build --release --quiet)

rm -rf "$work"; mkdir -p "$work/queries" "$res"

# Reference arguments: every track, stored under its own name.
store_args=()
for f in "$raw"/*.raw; do store_args+=("$f" "$(basename "$f" .raw).ogg"); done

# Query excerpts: 20 s from 10 s into each track (or what is left of it).
query_args=()
for f in "$raw"/*.raw; do
  q="$work/queries/$(basename "$f")"
  dd if="$f" of="$q" bs=64000 skip=10 count=20 status=none
  [ -s "$q" ] || cp "$f" "$q"
  query_args+=("$q" "$(basename "$f" .raw)-excerpt.ogg")
done
single="$work/queries/$(basename "$raw/drese-midi.raw")"
seconds=$(cat "$raw"/*.raw | wc -c | awk '{printf "%.0f", $1 / 64000}')

home_for() { echo "$work/home-$1"; }
fresh_db() { rm -rf "$(home_for "$1")"; mkdir -p "$(home_for "$1")/.olaf/db"; }

echo "== equivalence"
for t in c rust; do
  [ $t = c ] && b=$C || b=$R
  fresh_db $t; h=$(home_for $t)
  HOME=$h $b print "${store_args[@]}" > "$work/$t.print" 2>/dev/null
  HOME=$h $b store "${store_args[@]}" > "$work/$t.store" 2>/dev/null
  HOME=$h $b query "${query_args[@]}" > "$work/$t.query" 2>/dev/null
  HOME=$h $b stats > "$work/$t.stats" 2>/dev/null
done
for o in print store query stats; do
  if cmp -s "$work/c.$o" "$work/rust.$o"; then
    echo "  $o: identical ($(wc -l < "$work/c.$o") lines)"
  else
    echo "  $o: DIFFERENT"; diff "$work/c.$o" "$work/rust.$o" | head; exit 1
  fi
done

hf() {
  local name=$1 n=$2; shift 2
  echo "== $name"
  hyperfine -N --warmup 3 --runs "$n" --style basic \
    --export-json "$res/$name.json" --export-markdown "$res/$name.md" "$@"
}

hf print "$runs" \
  -n C "env HOME=$(home_for c) $C print ${store_args[*]}" \
  -n Rust "env HOME=$(home_for rust) $R print --threads 1 ${store_args[*]}"

hf print-parallel "$runs" \
  -n C "env HOME=$(home_for c) $C print ${store_args[*]}" \
  -n Rust "env HOME=$(home_for rust) $R print ${store_args[*]}"

hf store "$runs" \
  --prepare "rm -rf $work/home-bench; mkdir -p $work/home-bench/.olaf/db" \
  -n C "env HOME=$work/home-bench $C store ${store_args[*]}" \
  -n Rust "env HOME=$work/home-bench $R store --threads 1 ${store_args[*]}"

# The Rust store fingerprints files in parallel by default (all cores).
hf store-parallel "$runs" \
  --prepare "rm -rf $work/home-bench; mkdir -p $work/home-bench/.olaf/db" \
  -n C "env HOME=$work/home-bench $C store ${store_args[*]}" \
  -n Rust "env HOME=$work/home-bench $R store ${store_args[*]}"

hf query-batch "$runs" \
  -n C "env HOME=$(home_for c) $C query ${query_args[*]}" \
  -n Rust "env HOME=$(home_for rust) $R query --threads 1 ${query_args[*]}"

hf query-batch-parallel "$runs" \
  -n C "env HOME=$(home_for c) $C query ${query_args[*]}" \
  -n Rust "env HOME=$(home_for rust) $R query ${query_args[*]}"

hf query-single $((runs * 10)) \
  -n C "env HOME=$(home_for c) $C query $single q.ogg" \
  -n Rust "env HOME=$(home_for rust) $R query $single q.ogg"

hf stats $((runs * 10)) \
  -n C "env HOME=$(home_for c) $C stats" \
  -n Rust "env HOME=$(home_for rust) $R stats"

{
  echo "corpus_tracks=$(ls "$raw"/*.raw | wc -l)"
  echo "corpus_seconds=$seconds"
  echo "c_binary_bytes=$(stat -c %s "$C")"
  echo "rust_binary_bytes=$(stat -c %s "$R")"
  echo "c_stripped_bytes=$(strip -o "$work/c.stripped" "$C" && stat -c %s "$work/c.stripped")"
  echo "rust_stripped_bytes=$(strip -o "$work/r.stripped" "$R" && stat -c %s "$work/r.stripped")"
  echo "cores=$(nproc)"
  echo "rust_build=${OLAF_RS_LABEL:-default release build}"
  echo "cpu=$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //')"
  echo "cc=$(cc --version | head -1)"
  echo "rustc=$(rustc --version)"
} > "$res/env.txt"
python3 "$here/summarize.py" "$res"
