#!/bin/bash
# Record the C output that `cargo test` compares the embedded Rust code with
# (rust/olaf/tests/embedded.rs). Run it again only when the expected output
# should change, and review the diff.
#
#   rust/bench/record_embedded_cases.sh
#
# rust/mem-cases/: olaf_session.sh runs of C's olaf_mem (`make mem`, with the
#   reference header in the repository), in the format of rust/app-cases/.
# rust/esp32-cases/: reference.h, the header C's olaf_mem stores for the
#   drese-midi fixture, and what the ESP32 sketch's audio path
#   (rust/esp32/host/sketch_host.c, built with that header) prints for each
#   fixture, whole (<name>.out) and from 2 s to 10 s (<name>.excerpt.out).
#   The 16-bit input is the decoded fixture at 1/40 of full scale, rounded
#   half to even, as the test computes it.
#
# Needs gcc, ffmpeg and python3.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/.." && pwd)
root=$(cd "$rust/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

compile() { # dir header sources... -> objects in dir
	local dir=$1 header=$2
	shift 2
	mkdir -p "$dir/src"
	cp -r "$root/src/." "$dir/src/"
	cp "$header" "$dir/src/olaf_fp_ref_mem.h"
	(
		cd "$dir"
		for f in "$@"; do
			case $f in
			*config.c | *cache.c) std="-std=c11 -D_POSIX_C_SOURCE=200809L" ;;
			*) std="-std=gnu11" ;;
			esac
			gcc -c -Isrc -Isrc/vendored/pffft -Isrc/vendored/c-algorithms -Dmem $std -O2 -w "$f"
		done
	)
}

compile "$work/mem" "$root/src/olaf_fp_ref_mem.h" src/vendored/pffft/pffft.c \
	src/vendored/c-algorithms/hash-table.c src/olaf_max_filter_perceptual_van_herk.c src/olaf.c \
	src/olaf_db_mem.c src/olaf_db_id.c src/olaf_fp_db_writer_mem.c src/olaf_fp_file_writer.c \
	src/olaf_fp_db_writer_cache.c src/olaf_runner.c src/olaf_stream_processor.c src/olaf_features.c \
	src/olaf_ep_extractor.c src/olaf_fp_extractor.c src/olaf_reader_stream.c src/olaf_fp_matcher.c \
	src/olaf_config.c
gcc -o "$work/olaf_mem" "$work"/mem/*.o -lm

# --- olaf_mem cases -------------------------------------------------------
cases="$rust/mem-cases"
rm -rf "$cases"
mkdir -p "$cases"
record() { # name args...
	local name=$1
	shift
	{
		printf 'bin.name = "olaf_mem"\nargs = ['
		local sep=""
		for a in "$@"; do
			printf '%s"%s"' "$sep" "$(printf '%s' "$a" | sed 's/\\/\\\\/g; s/"/\\"/g')"
			sep=", "
		done
		printf ']\nstatus.code = 0\n'
	} > "$cases/$name.toml"
	# Through a pipe: olaf_session.sh reopens /dev/stdout, which on a file
	# would start writing at offset 0 again.
	sh "$rust/olaf_session.sh" "$work/olaf_mem" "$@" 2> "$cases/$name.stderr" | cat > "$cases/$name.stdout"
	# CPU times differ from run to run.
	sed -i -E 's/in [0-9.]+s \([-a-z0-9.]+ times realtime\)/in [..]/' "$cases/$name.stderr"
}
record noargs
record unknown frobnicate
record stats stats
record has has a.mp3 1051039 ""
record name-to-id name_to_id 1051039.mp3
record name-to-id-text name_to_id "névé.mp3"
record missing query /nonexistent.raw x.mp3
record empty print @empty x
record odd query @odd x
record stdin-query stdin=@vibe-ace query
record stdin-print stdin=@drese-midi print
record nohome nohome store @solo-trumpet trumpet
for f in drese-midi vibe-ace hungarian-dance solo-trumpet; do
	for cmd in print store query delete; do
		record "$f-$cmd" "$cmd" "@$f" "$f"
	done
done
record excerpt-query query @drese-midi:2:8 drese-excerpt
record odd-args query @drese-midi
record two-files print @drese-midi drese @solo-trumpet trumpet
record two-queries query @drese-midi:2:8 a @vibe-ace b
record store-cached tofile=cache.csv print @solo-trumpet trumpet -- store_cached cache.csv missing.csv

# --- ESP32 sketch cases ---------------------------------------------------
esp="$rust/esp32-cases"
rm -rf "$esp"
mkdir -p "$esp"
for f in drese-midi vibe-ace hungarian-dance solo-trumpet; do
	ffmpeg -nostdin -loglevel error -y -i "$rust/fixtures/$f.ogg" -ac 1 -ar 16000 -f f32le "$work/$f.raw"
done
(cd "$work" && HOME="$work" "$work/olaf_mem" store "$work/drese-midi.raw" drese-midi > "$esp/reference.h" 2> /dev/null)
compile "$work/sketch" "$esp/reference.h" src/vendored/pffft/pffft.c src/vendored/c-algorithms/hash-table.c \
	src/olaf_config.c src/olaf_db_mem.c src/olaf_features.c src/olaf_ep_extractor.c \
	src/olaf_fp_extractor.c src/olaf_fp_matcher.c src/olaf_max_filter_perceptual_van_herk.c \
	"$rust/esp32/host/sketch_host.c"
gcc -o "$work/sketch_host" "$work"/sketch/*.o -lm
python3 - "$work" <<'EOF'
import array, os, sys
work = sys.argv[1]
for name in ['drese-midi', 'vibe-ace', 'hungarian-dance', 'solo-trumpet']:
    a = array.array('f')
    with open(os.path.join(work, name + '.raw'), 'rb') as f:
        a.frombytes(f.read())
    s = array.array('h', (max(-32768, min(32767, round(x * 32768 / 40))) for x in a))
    with open(os.path.join(work, name + '.s16'), 'wb') as f:
        s.tofile(f)
    with open(os.path.join(work, name + '.excerpt.s16'), 'wb') as f:
        s[32000:32000 + 128000].tofile(f)
EOF
for f in "$work"/*.s16; do
	env -u HOME "$work/sketch_host" < "$f" > "$esp/$(basename "$f" .s16).out"
done
echo "recorded $(ls "$cases"/*.toml | wc -l) olaf_mem cases and $(ls "$esp"/*.out | wc -l) sketch cases"
