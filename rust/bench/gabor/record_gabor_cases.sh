#!/bin/bash
# Record the C output that `cargo test` compares the Rust Gabor pipeline with
# (rust/olaf/tests/gabor.rs), from the fixtures in rust/fixtures. Run it
# again only when the expected output should change, and review the diff.
#
#   rust/bench/gabor/record_gabor_cases.sh
#
# rust/gabor-cases/diag.txt and cache.txt: FNV-1a 64 hashes and sizes of the
# diagnostics (with and without spectra) and cache outputs per preset and
# fixture. <preset>.out: what gabor_c.c prints when it stores the fixtures,
# queries excerpts and sped-up excerpts (file and live; also reporting
# candidates, and for robust with every lookup policy), deletes two
# fixtures and queries again.
#
# reports.txt: per case of reports_cases.c (the runner's report bookkeeping),
# an FNV-1a 64 hash of its output and its first line.
#
# diag-edges.txt: diagnostics hashes for edge settings (see the loop below).
#
# log_peaks.txt: the peaks of log_peaks_cases.c's generated spectra.
#
# geometry.txt: per randomized case of geometry_cases.c, an FNV-1a 64 hash
# of its output and its first line. rust/olaf/src/geometry/cases.rs prints
# the same text; `./gc N` in a scratch build shows a case in full.
#
# Needs gcc, ffmpeg and python3.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out="$root/rust/gabor-cases"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
S="$root/src"; V="$S/vendored"
gcc -O2 -std=gnu11 -DOLAF_GABOR -I"$S" -I"$V/gbr/src" -I"$V/pffft" -I"$V/c-algorithms" -I"$V/lmdb" \
	"$here/gabor_c.c" "$S"/olaf_{config,db,db_id,diagnostics,ep_extractor,features,fp_extractor,gabor,geometry,log_peaks,max_filter_perceptual_van_herk,spectral_frontend}.c \
	"$V"/gbr/src/*.c "$V/pffft/pffft.c" "$V/c-algorithms/hash-table.c" "$V/lmdb/mdb.c" "$V/lmdb/midl.c" \
	-lm -lpthread -o "$work/c"
fixtures=(drese-midi hungarian-dance solo-trumpet vibe-ace)
cd "$work"
for f in "${fixtures[@]}"; do
	ffmpeg -nostdin -loglevel error -i "$root/rust/fixtures/$f.ogg" -ac 1 -ar 16000 -f f32le "$f.raw"
	python3 -I "$here/make_queries.py" "$f.raw" .
done
# All fixtures back to back: long enough for the windowed file reports.
cat "${fixtures[@]/%/.raw}" >mix.raw
fnv() { python3 -I -c '
import sys
h = 0xcbf29ce484222325
d = open(sys.argv[1], "rb").read()
for b in d:
    h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
print("%016x %d" % (h, len(d)))' "$1"; }
mkdir -p "$out"
: >"$out/diag.txt"; : >"$out/cache.txt"
for preset in olaf gabor-pair gabor-triplet robust; do
	for f in "${fixtures[@]}"; do
		./c diag $preset "$f.raw" >d.out
		echo "$preset $f 0 $(fnv d.out)" >>"$out/diag.txt"
		./c diag $preset "$f.raw" spectra >d.out
		echo "$preset $f 1 $(fnv d.out)" >>"$out/diag.txt"
		[ $preset = olaf ] && continue
		./c cache $preset "$f.raw" c.tdb c.meta >c.out
		cat c.out c.tdb c.meta >all.out
		echo "$preset $f $(fnv all.out)" >>"$out/cache.txt"
	done
	[ $preset = olaf ] && continue
	rm -rf db && mkdir db
	{
		./c store $preset db/ "${fixtures[@]/%/.raw}"
		for f in "${fixtures[@]}"; do ./c query $preset db/ "$f.clip.raw" "$f.fast.raw"; done
		./c query $preset db/ drese-midi.fast.raw live
		./c query $preset db/ mix.raw
		OLAF_MAX_RESULTS=1 ./c query $preset db/ mix.raw
		OLAF_MIN_MATCH=4 OLAF_MAX_RESULTS=3 ./c query $preset db/ mix.raw
		OLAF_EVERY=1 OLAF_KEEP_FOR=2 ./c query $preset db/ mix.raw live
		OLAF_EVERY=2 OLAF_KEEP_FOR=0 OLAF_MIN_MATCH=4 ./c query $preset db/ mix.raw live
		OLAF_EVERY=1 OLAF_KEEP_FOR=0.5 ./c query $preset db/ mix.raw live
		OLAF_CANDIDATES=1 ./c query $preset db/ "${fixtures[@]/%/.fast.raw}"
		if [ $preset = robust ]; then
			for l in 0 1 2 3 5; do
				for f in "${fixtures[@]}"; do OLAF_LOOKUP=$l ./c query $preset db/ "$f.clip.raw" "$f.fast.raw"; done
			done
		fi
		./c delete $preset db/ drese-midi.raw vibe-ace.raw
		for f in "${fixtures[@]}"; do ./c query $preset db/ "$f.clip.raw"; done
	} >"$out/$preset.out"
done
# Diagnostics with edge settings on the first second of a fixture: bands,
# frequency range, reference, sample rate, hop and index combinations.
head -c 64000 solo-trumpet.raw >short.raw
: >"$out/diag-edges.txt"
for preset in olaf gabor-pair gabor-triplet robust; do
	for b in "24 100 4000 440" "12 440 880 440" "36 4000 100 440" "600 100 4000 440" \
		"24 0 8000 440" "24 20 7999 440" "48 220 3520 220" "24 100 4000 0"; do
		read -r bands low high ref <<<"$b"
		for r in "16000 128 5" "8000 64 5" "16000 0 5" "0 128 5" "16000 128 2"; do
			read -r sr hop index <<<"$r"
			OLAF_BANDS=$bands OLAF_LOW=$low OLAF_HIGH=$high OLAF_REF=$ref OLAF_SR=$sr OLAF_HOP=$hop \
				OLAF_INDEX=$index ./c diag $preset short.raw spectra >d.out
			echo "$preset $bands $low $high $ref $sr $hop $index $(fnv d.out)" >>"$out/diag-edges.txt"
		done
	done
done
gcc -O2 -std=gnu11 -DOLAF_GABOR -I"$S" -I"$V/gbr/src" -I"$V/pffft" -I"$V/c-algorithms" -I"$V/lmdb" \
	"$here/reports_cases.c" "$S"/olaf_{config,db,db_id,diagnostics,ep_extractor,features,fp_extractor,geometry,log_peaks,max_filter_perceptual_van_herk,spectral_frontend}.c \
	"$V"/gbr/src/*.c "$V/pffft/pffft.c" "$V/c-algorithms/hash-table.c" "$V/lmdb/mdb.c" "$V/lmdb/midl.c" \
	-lm -lpthread -o rc
./rc 200 | python3 -I -c '
import sys
for c in sys.stdin.read().split("case ")[1:]:
    c = "case " + c
    h = 0xcbf29ce484222325
    for b in c.encode():
        h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
    print("%016x %s" % (h, c.split("\n")[0]))' >"$out/reports.txt"
gcc -O2 -std=gnu11 -I"$S" "$here/log_peaks_cases.c" "$S/olaf_log_peaks.c" -lm -o lp
./lp >"$out/log_peaks.txt"
gcc -O2 -std=gnu11 -DOLAF_INSPECTOR -I"$S" -I"$V/c-algorithms" "$here/geometry_cases.c" \
	"$S"/olaf_{geometry,fp_extractor,ep_extractor,config,max_filter_perceptual_van_herk}.c -lm -o gc
./gc 20 | python3 -I -c '
import sys
cases = sys.stdin.read().split("case ")[1:]
for c in cases:
    c = "case " + c
    h = 0xcbf29ce484222325
    for b in c.encode():
        h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
    print("%016x %s" % (h, c.split("\n")[0]))' >"$out/geometry.txt"
gcc -O2 -std=gnu11 -I"$V/gbr/src" -I"$V/pffft" "$here/grid_cases.c" "$V"/gbr/src/*.c "$V/pffft/pffft.c" \
	-lm -o grc
./grc 120 | python3 -I -c '
import sys
for c in sys.stdin.read().split("case ")[1:]:
    c = "case " + c
    h = 0xcbf29ce484222325
    for b in c.encode():
        h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
    print("%016x %s" % (h, c.split("\n")[0]))' >"$out/grid.txt"
gcc -O2 -std=gnu11 -I"$V/gbr/src" -I"$V/pffft" "$here/analyze_cases.c" "$V"/gbr/src/*.c \
	"$V/pffft/pffft.c" -lm -o anc
./anc 60 | python3 -I -c '
import sys
for c in sys.stdin.read().split("case ")[1:]:
    c = "case " + c
    h = 0xcbf29ce484222325
    for b in c.encode():
        h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
    print("%016x %s" % (h, c.split("\n")[0]))' >"$out/analyze.txt"
echo "recorded in $out"
