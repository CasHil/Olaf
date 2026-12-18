#!/bin/bash
# Compare the Rust Gabor pipeline with the C build, byte for byte, for the
# gabor-pair, gabor-triplet and robust presets over the test corpus (and
# the diagnostics of the FFT preset olaf):
#   - diagnostics JSON Lines with every spectrum, peak and fingerprint,
#   - cache mode (fingerprint and metadata files),
#   - store into LMDB, then query excerpts and sped-up excerpts in file and
#     live mode, then delete half and query again.
# Needs rust/bench/fetch_corpus.sh first.
#
#   rust/bench/gabor/gabor_check.sh [corpus-dir]
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
crate="$root/rust/olaf"
corpus=${1:-$root/rust/bench/corpus/raw}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
S="$root/src"; V="$S/vendored"
gcc -O2 -std=gnu11 -DOLAF_GABOR -I"$S" -I"$V/gbr/src" -I"$V/pffft" -I"$V/c-algorithms" -I"$V/lmdb" \
	"$here/gabor_c.c" "$S"/olaf_{config,db,db_id,diagnostics,ep_extractor,features,fp_extractor,gabor,geometry,log_peaks,max_filter_perceptual_van_herk,spectral_frontend}.c \
	"$V"/gbr/src/*.c "$V/pffft/pffft.c" "$V/c-algorithms/hash-table.c" "$V/lmdb/mdb.c" "$V/lmdb/midl.c" \
	-lm -lpthread -o "$work/c" || exit 1
(cd "$crate" && cargo build -q --release --example gabor_run) || exit 1
rust="$crate/target/release/examples/gabor_run"
files=("$corpus"/*.raw)
[ ${#files[@]} -gt 0 ] && [ -e "${files[0]}" ] || { echo "no corpus in $corpus"; exit 1; }
mkdir -p "$work/q"
for f in "${files[@]}"; do python3 -I "$here/make_queries.py" "$f" "$work/q"; done
queries=("$work"/q/*.raw)
pass=0 fail=0
check() { # name, then the two output files
	if cmp -s "$2" "$3"; then pass=$((pass + 1)); else fail=$((fail + 1)); echo "DIFFERENT: $1"; diff "$2" "$3" | head -5; fi
}
for preset in olaf gabor-pair gabor-triplet robust; do
	for f in "${files[@]}" "${queries[@]::4}"; do
		b=$(basename "$f")
		"$work/c" diag $preset "$f" spectra >"$work/c.out"; "$rust" diag $preset "$f" spectra >"$work/r.out"
		check "$preset diag $b" "$work/c.out" "$work/r.out"
		[ $preset = olaf ] && continue
		"$work/c" cache $preset "$f" "$work/c.tdb" "$work/c.meta" >"$work/c.out"
		"$rust" cache $preset "$f" "$work/r.tdb" "$work/r.meta" >"$work/r.out"
		check "$preset cache $b" <(cat "$work/c.out" "$work/c.tdb" "$work/c.meta") <(cat "$work/r.out" "$work/r.tdb" "$work/r.meta")
	done
	[ $preset = olaf ] && continue
	for side in c r; do
		bin="$work/c"; [ $side = r ] && bin=$rust
		db="$work/db-$side/"; mkdir -p "$db"
		{
			"$bin" store $preset "$db" "${files[@]}"
			"$bin" query $preset "$db" "${queries[@]}"
			for q in "${queries[@]::6}"; do "$bin" query $preset "$db" "$q" live; done
			OLAF_CANDIDATES=1 "$bin" query $preset "$db" "${queries[@]::8}"
			if [ $preset = robust ]; then
				for l in 0 1 2 3 5; do OLAF_LOOKUP=$l "$bin" query $preset "$db" "${queries[@]}"; done
			fi
			"$bin" delete $preset "$db" "${files[@]::8}"
			"$bin" query $preset "$db" "${queries[@]}"
		} >"$work/$side.out" 2>&1
		rm -rf "$db"
	done
	check "$preset store/query/delete" "$work/c.out" "$work/r.out"
	echo "$preset: $(grep -c '^match' "$work/c.out") matches reported"
done
echo "$pass identical, $fail different"
[ $fail -eq 0 ]
