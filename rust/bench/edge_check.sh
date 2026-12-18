#!/bin/bash
# Compare olaf_c and olaf_rs on edge-case audio: print, store, query, stats.
#   rust/bench/edge_check.sh [rust binary]
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
C="$root/bin/olaf_core"
R=${1:-$root/rust/olaf/target/release/olaf_rs}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 "$here/edge_cases.py" "$work/audio" "$here/corpus/raw"
fail=0
run() { # tag bin
  local h="$work/home-$1"; mkdir -p "$h/.olaf/db"
  for f in "$work"/audio/*.raw; do
    n=$(basename "$f" .raw)
    for cmd in print store query; do
      HOME=$h "$2" $cmd "$f" "$n.wav" > "$work/$1.$n.$cmd" 2> "$work/$1.$n.$cmd.err"
      echo "exit $?" >> "$work/$1.$n.$cmd"
      sed -i -E 's/in [0-9.]+s \([-a-z0-9.]+ times realtime\)/in TIME/' "$work/$1.$n.$cmd.err"
    done
  done
  HOME=$h "$2" stats > "$work/$1.stats" 2>&1
}
run c "$C"; run r "$R"
for f in "$work"/c.*; do
  g="$work/r.${f#"$work"/c.}"
  cmp -s "$f" "$g" || { echo "DIFF ${f#"$work"/c.}"; diff "$f" "$g" | head -5; fail=1; }
done
n=$(ls "$work"/audio/*.raw | wc -l)
[ $fail = 0 ] && echo "edge cases: all identical ($n inputs x print/store/query + stats)"
exit $fail
