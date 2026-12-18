#!/bin/bash
# Compare the C in-memory build (`make mem`, bin/olaf_mem) with the Rust
# olaf_mem, byte for byte, on stdout, stderr (CPU times masked) and exit codes.
#
#   rust/bench/mem_check.sh
#
# 1. With the reference header in the repository: every command, argument
#    errors, standard input, and print/store/query/delete on the benchmark
#    corpus and the edge-case audio.
# The no_std build of the crate (rust/nostd-check) must print the same
# fingerprints and matches.
# 2. For a few corpus tracks: the header `store` prints must be identical,
#    then both programs are rebuilt with that header compiled in and query
#    excerpts of every corpus track against it.
#
# Needs gcc, cargo and the corpus (rust/bench/fetch_corpus.sh).
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
corpus="$here/corpus/raw"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

build_c() { # header -> $work/c-<n>/olaf_mem
	local dir="$work/c-$2"
	mkdir -p "$dir/src"
	cp -r "$root/src/." "$dir/src/"
	cp "$1" "$dir/src/olaf_fp_ref_mem.h"
	(
		cd "$dir" || exit 1
		inc="-Isrc -Isrc/vendored/pffft -Isrc/vendored/c-algorithms"
		for f in src/vendored/pffft/pffft.c src/vendored/c-algorithms/hash-table.c \
			src/olaf_max_filter_perceptual_van_herk.c src/olaf.c src/olaf_db_mem.c src/olaf_db_id.c \
			src/olaf_fp_db_writer_mem.c src/olaf_fp_file_writer.c src/olaf_fp_db_writer_cache.c \
			src/olaf_runner.c src/olaf_stream_processor.c src/olaf_features.c src/olaf_ep_extractor.c \
			src/olaf_fp_extractor.c src/olaf_reader_stream.c src/olaf_fp_matcher.c src/olaf_config.c; do
			case $f in
			*config.c | *cache.c) std="-std=c11 -D_POSIX_C_SOURCE=200809L" ;;
			*pffft.c | src/olaf.c) std="-std=gnu11" ;;
			*) std="-std=c11" ;;
			esac
			gcc -c $inc -Dmem $std -O2 -w "$f" || exit 1
		done
		gcc -o olaf_mem ./*.o -lc -lm -ffast-math
	) || { echo "C build failed"; exit 2; }
}

build_rust() { # header n -> $work/r-<n>/release/olaf_mem and the no_std check
	OLAF_FP_REF_MEM="$1" CARGO_TARGET_DIR="$work/r-$2" \
		cargo build -q --release --bin olaf_mem --manifest-path "$root/rust/olaf/Cargo.toml" ||
		{ echo "Rust build failed"; exit 2; }
	OLAF_FP_REF_MEM="$1" CARGO_TARGET_DIR="$work/n-$2" \
		cargo build -q --release --manifest-path "$root/rust/nostd-check/Cargo.toml" ||
		{ echo "no_std check build failed"; exit 2; }
}

nostd() { # name mode file: the no_std build's stdout against olaf_mem's (in c.<name>)
	"$N" "$2" "$3" > "$work/out/n.$1" 2> /dev/null
	head -n -1 "$work/out/c.$1" > "$work/out/c.$1.stdout"
	if ! cmp -s "$work/out/c.$1.stdout" "$work/out/n.$1"; then
		echo "DIFF no_std $1"
		diff "$work/out/c.$1.stdout" "$work/out/n.$1" | head -6
		fail=1
	fi
	cases=$((cases + 1))
}

run() { # out-file bin args... (HOME is private, stdin from $STDIN or /dev/null)
	local out=$1 bin=$2; shift 2
	(cd "$work/cwd" && HOME="$work/home" "$bin" "$@" < "${STDIN:-/dev/null}" > "$out" 2> "$out.err")
	echo "exit $?" >> "$out"
	sed -i -E 's/in [0-9.]+s \([-a-z0-9.]+ times realtime\)/in TIME/' "$out.err"
}

compare() { # name: compares c.<name> with r.<name>
	for suffix in "" .err; do
		if ! cmp -s "$work/out/c.$1$suffix" "$work/out/r.$1$suffix"; then
			echo "DIFF $1$suffix"
			diff "$work/out/c.$1$suffix" "$work/out/r.$1$suffix" | head -6
			fail=1
		fi
	done
	cases=$((cases + 1))
}

both() { # name args...
	local name=$1; shift
	run "$work/out/c.$name" "$C" "$@"
	run "$work/out/r.$name" "$R" "$@"
	compare "$name"
}

mkdir -p "$work/out" "$work/home" "$work/cwd"
cases=0

# 1. The reference in the repository.
build_c "$root/src/olaf_fp_ref_mem.h" 0
build_rust "$root/src/olaf_fp_ref_mem.h" 0
C="$work/c-0/olaf_mem"
R="$work/r-0/release/olaf_mem"
N="$work/n-0/release/olaf-nostd-check"

python3 "$here/edge_cases.py" "$work/edge" "$corpus" > /dev/null
both noargs
both unknown frobnicate
both stats stats
both has has a.mp3 1051039 ""
both name_to_id name_to_id 1051039.mp3
both odd query "$corpus/drese-midi.raw"
both missing query /nonexistent.raw x.mp3
printf '%s\n' "123, 4" "567, 8" "9" > "$work/cwd/cache.csv"
both store_cached store_cached cache.csv missing.csv
STDIN="$corpus/drese-tempo.raw" both stdin query
STDIN="$corpus/drese-tempo.raw" both stdin_print print
for f in "$corpus"/*.raw "$work"/edge/*.raw; do
	n=$(basename "$f" .raw)
	for cmd in print store query delete; do
		both "$n.$cmd" $cmd "$f" "$n"
	done
	nostd "$n.print" print "$f"
	nostd "$n.query" query "$f"
done

# 2. References made from corpus tracks, queried with excerpts.
i=0
for ref in drese-midi Kevin_MacLeod_-_Vibe_Ace 198-209-0000 pibble; do
	i=$((i + 1))
	both "ref$i.store" store "$corpus/$ref.raw" "$ref"
	head -n -1 "$work/out/c.ref$i.store" > "$work/ref$i.h"
	build_c "$work/ref$i.h" "$i"
	build_rust "$work/ref$i.h" "$i"
	C="$work/c-$i/olaf_mem"
	R="$work/r-$i/release/olaf_mem"
	N="$work/n-$i/release/olaf-nostd-check"
	for f in "$corpus"/*.raw; do
		n=$(basename "$f" .raw)
		# 12 s excerpt from 4 s in (16 kHz float: 64000 bytes a second).
		tail -c +256001 "$f" | head -c 768000 > "$work/excerpt.raw"
		both "ref$i.$n.excerpt" query "$work/excerpt.raw" "$n.excerpt"
		nostd "ref$i.$n.excerpt" query "$work/excerpt.raw"
		both "ref$i.$n.full" query "$f" "$n"
		nostd "ref$i.$n.full" query "$f"
	done
	STDIN="$corpus/$ref.raw" both "ref$i.stdin" query
done

[ $fail = 0 ] && echo "olaf_mem: all $cases cases identical (stdout, stderr, exit code; no_std: stdout)"
exit $fail
