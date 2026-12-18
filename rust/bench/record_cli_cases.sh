#!/bin/bash
# Record what upstream's desktop CLI (the Zig `olaf`) prints, for the replay
# test of the Rust CLI (rust/cli/tests/cases.rs). Run it again only when the
# expected output should change, and review the diff.
#
#   rust/bench/record_cli_cases.sh <upstream olaf binary>
#
# Build the reference from upstream's targets/cli with Zig 0.17.1:
#   zig build -Doptimize=ReleaseFast -Dcpu=baseline
# (a build for the native CPU decodes some formats a few float bits apart;
# upstream's releases are baseline builds).
#
# Each case is a cli_session.sh run, stored like rust/app-cases: <name>.toml
# with the arguments, <name>.stdout and <name>.stderr. Times, speeds and
# FFmpeg's pointers are written as [..], which matches any text in a line.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/.." && pwd)
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
cases="$rust/cli-cases"
find "$cases" -maxdepth 1 -type f \( -name '*.toml' -o -name '*.stdout' -o -name '*.stderr' \) -delete

normalize() {
	sed -E \
		-e 's/0x[0-9a-f]{4,}/0x[..]/g' \
		-e 's/ in [0-9.]+s \([0-9]+ times realtime\)/ in [..]/g' \
		-e 's/"(cpu_seconds|realtime_factor|search_time_seconds|fingerprints_per_cpu_second|extraction_time_seconds|total_time_seconds|seconds|times_realtime)": ?[0-9.e+-]+/"\1":[..]/g' \
		-e 's/^(store,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*),[0-9.]+,[0-9.]+,[0-9]+$/\1,[..]/'
}

record() { # name step-args...
	local name=$1 sep="" a
	shift
	{
		printf 'bin.name = "olaf"\nargs = ['
		for a in "$@"; do
			a=${a//\\/\\\\}
			a=${a//\"/\\\"}
			printf '%s"%s"' "$sep" "$a"
			sep=", "
		done
		printf ']\nfs.sandbox = true\n'
	} > "$cases/$name.toml"
	timeout 120 sh "$rust/cli/cli_session.sh" "$bin" "$@" \
		> "$cases/$name.stdout.raw" 2> "$cases/$name.stderr.raw"
	normalize < "$cases/$name.stdout.raw" > "$cases/$name.stdout"
	normalize < "$cases/$name.stderr.raw" > "$cases/$name.stderr"
	rm "$cases/$name.stdout.raw" "$cases/$name.stderr.raw"
}

# --- help and argument errors ----------------------------------------------
record help help -- --help -- -h
for c in to_wav to_raw stats store query has clear delete print cache store_cached dedup rest; do
	record "help-$c" help "$c" -- "$c" --help
done
record help-rest-sub rest store --help -- rest serve --help -- rest serve-lb --help -- rest query --help -- rest has --help
record unknown-command nope -- help nope -- rest nope -- rest
record usage-errors store -- query --bogus -- query --threads -- query --threads x a.ogg -- \
	query --threads 0 drese-midi.ogg -- query --threads 99999999999999999999 drese-midi.ogg -- \
	store --format xml drese-midi.ogg -- query --format human drese-midi.ogg -- has --format csv drese-midi.ogg -- \
	has --threshold -1 drese-midi.ogg -- stats --limit x -- stats --limit -- store --with-ids drese-midi.ogg -- \
	store - -- store --with-ids - -- query drese-midi.ogg - -- stats --stdin-format f32le -- \
	query --stdin-format s16le - -- clear --bogus -- stats extra.ogg
record flags-per-command stats --fragmented -- store --no-identity-match drese-midi.ogg -- to_wav --threads 2 drese-midi.ogg -- \
	delete --format json drese-midi.ogg -- has --fragmented drese-midi.ogg -- print --format json drese-midi.ogg -- \
	cache --skip-store drese-midi.ogg -- dedup --listen 1 . -- query -f drese-midi.ogg -- store_cached --threads 2 -- \
	store -n 2 drese-midi.ogg -- query --files drese-midi.ogg -- query --db drese-midi.ogg -- query --verbose drese-midi.ogg
record no-home nohome stats -- nohome store drese-midi.ogg -- nohome help
record missing-files query missing.ogg -- store missing.ogg nothing/ -- has missing.ogg -- delete missing.ogg

# --- configuration ---------------------------------------------------------
record config-default config
for c in lite robust gabor-pair pair custom verbose unknown-key bounds bad-preset bad-type bad-json not-object bad-fragments; do
	record "config-$c" "config=$c" config -- stats
done

# --- decoding ----------------------------------------------------------------
record to-wav to_wav vibe-ace.mp3 hungarian-dance.flac drese-midi.wav solo-trumpet.m4a vibe-ace-cut.opus hungarian-dance-24.wav drese-midi.ogg -- \
	to_raw vibe-ace.mp3 hungarian-dance-24.wav -- to_wav vibe-ace.mp3 -- to_wav -f vibe-ace.mp3 -- to_raw not-audio.mp3 empty.wav missing.ogg
record to-wav-threads sort to_wav --threads 3 vibe-ace.mp3 hungarian-dance.flac solo-trumpet.m4a vibe-ace-cut.opus
record to-wav-folder sort to_raw .

# --- store, query, delete ------------------------------------------------------
record store-formats store vibe-ace.mp3 -- store --format csv hungarian-dance.flac -- store --format json solo-trumpet.m4a drese-midi.wav -- \
	store vibe-ace.mp3 -- store -f vibe-ace.mp3 -- stats
record store-ids store --with-ids vibe-ace.mp3 101 drese-midi.ogg 202 -- stats --files -- query --with-ids vibe-ace-cut.opus 7 -- \
	store --with-ids hungarian-dance.flac 0 -- store --with-ids hungarian-dance.flac abc
# Threads store in any order, which changes the database size: no stats here.
record store-threads sort store --threads 4 . -- sort query --threads 3 vibe-ace-cut.opus drese-midi.ogg hungarian-dance-24.wav
record store-failures store not-audio.mp3 empty.wav drese-midi.ogg -- store --format json not-audio.mp3 -- store --format csv empty.wav
record query-formats store vibe-ace.mp3 hungarian-dance.flac drese-midi.ogg -- query vibe-ace-cut.opus hungarian-dance-24.wav -- \
	query --format json vibe-ace-cut.opus hungarian-dance-24.wav solo-trumpet.m4a -- query --no-identity-match vibe-ace.mp3 -- \
	query --format json --no-identity-match vibe-ace.mp3 drese-midi.ogg
record query-fragmented store vibe-ace.ogg drese-midi.ogg -- query --fragmented vibe-ace-cut.opus drese-midi.ogg -- \
	query --fragmented --format json drese-midi.ogg -- config=custom store vibe-ace.ogg drese-midi.ogg -- \
	config=custom query --fragmented vibe-ace-cut.opus drese-midi.ogg
record query-empty-db query vibe-ace.mp3 -- query --format json vibe-ace.mp3 -- stats -- stats --format json -- stats --format csv
record delete store vibe-ace.mp3 drese-midi.ogg -- delete drese-midi.ogg missing.ogg -- stats --files -- delete drese-midi.ogg -- \
	query drese-midi.ogg vibe-ace-cut.opus -- delete vibe-ace.mp3 -- stats
record stdin-raw to_raw drese-midi.ogg -- store --with-ids --stdin-format f32le - 99 stdin=drese-midi.raw -- \
	query --stdin-format f32le - stdin=drese-midi.raw -- query - stdin=drese-midi.ogg -- \
	query --format json - stdin=vibe-ace.mp3 -- store --with-ids - 5 stdin=vibe-ace.mp3 -- stats --files
record print print drese-midi.ogg

# --- print -------------------------------------------------------------------
record print-presets config=lite print drese-midi.ogg -- config=gabor-pair print drese-midi.ogg -- \
	config=gabor-triplet print drese-midi.ogg -- config=robust print drese-midi.ogg -- \
	config=robust-tuned print drese-midi.ogg -- config=gabor-custom print drese-midi.ogg
record print-verbose print --verbose ../clips/drese-midi-short.wav -- config=gabor-triplet print --verbose ../clips/drese-midi-short.wav -- \
	config=robust print --verbose ../clips/drese-midi-short.wav -- config=gabor-custom print --verbose ../clips/drese-midi-short.wav
record print-inputs print - stdin=drese-midi.wav -- to_raw drese-midi.ogg -- print --stdin-format f32le - stdin=drese-midi.raw -- \
	config=robust print - stdin=vibe-ace.mp3 -- print vibe-ace.mp3 hungarian-dance.flac -- print missing.ogg -- \
	print not-audio.mp3 -- print empty.wav -- config=robust print empty.wav -- print -- config=bounds print drese-midi.ogg

# --- Gabor presets -------------------------------------------------------------
for p in gabor-pair gabor-triplet robust; do
	record "preset-$p" config=$p store vibe-ace.mp3 hungarian-dance.flac drese-midi.ogg -- config=$p stats --verbose -- \
		config=$p query vibe-ace-cut.opus hungarian-dance-24.wav solo-trumpet.m4a -- \
		config=$p query --format json vibe-ace-cut.opus drese-midi.wav -- config=$p query --no-identity-match vibe-ace.mp3 -- \
		config=$p has vibe-ace-cut.opus solo-trumpet.m4a -- config=$p delete drese-midi.ogg -- config=$p stats --files -- \
		config=$p query drese-midi.wav
done
record gabor-lookups config=robust store vibe-ace.mp3 hungarian-dance.flac drese-midi.ogg -- \
	config=robust-broad query vibe-ace-cut.opus hungarian-dance-24.wav -- config=robust-anchor query vibe-ace-cut.opus hungarian-dance-24.wav -- \
	config=robust-candidates query vibe-ace-cut.opus solo-trumpet.m4a -- config=robust-candidates query --format json vibe-ace-cut.opus
record gabor-tuned config=robust-tuned store vibe-ace.mp3 drese-midi.ogg -- config=robust-tuned query vibe-ace-cut.opus drese-midi.wav -- \
	config=robust-tuned stats --db -- config=robust store vibe-ace.mp3 -- config=robust-ratio store vibe-ace.mp3 -- \
	config=gabor-custom store vibe-ace.mp3
record gabor-cache config=robust cache drese-midi.ogg vibe-ace.mp3 -- config=robust store_cached -- config=robust stats -- \
	config=robust query vibe-ace-cut.opus -- config=gabor-pair cache drese-midi.ogg -- config=gabor-pair store_cached -- \
	config=gabor-pair stats
record gabor-dedup config=robust dedup . -- config=robust dedup --format json --skip-store . -- \
	config=gabor-pair dedup --fragmented --skip-store vibe-ace.mp3 vibe-ace.ogg
record gabor-stdin config=robust store --with-ids - 7 stdin=vibe-ace.mp3 -- config=robust query - stdin=vibe-ace-cut.opus -- \
	config=robust query --format json - stdin=vibe-ace-cut.opus -- config=gabor-triplet store --with-ids - 8 stdin=drese-midi.ogg -- \
	to_raw drese-midi.ogg -- config=gabor-triplet query --stdin-format f32le - stdin=drese-midi.raw
record gabor-threads sort config=robust store --threads 3 vibe-ace.mp3 hungarian-dance.flac drese-midi.ogg solo-trumpet.m4a -- \
	sort config=robust query --threads 2 vibe-ace-cut.opus hungarian-dance-24.wav drese-midi.wav
record gabor-fragmented config=robust store vibe-ace.ogg drese-midi.ogg -- config=robust query --fragmented vibe-ace-cut.opus drese-midi.ogg -- \
	config=robust has --fragmented vibe-ace-cut.opus
record gabor-profile-mismatch store drese-midi.ogg -- config=robust store vibe-ace.mp3 -- config=robust query drese-midi.ogg -- \
	config=gabor-pair query drese-midi.ogg -- stats

# --- has ---------------------------------------------------------------------
record has store vibe-ace.mp3 hungarian-dance.flac -- has vibe-ace-cut.opus drese-midi.ogg -- has --format text vibe-ace-cut.opus drese-midi.ogg -- \
	has --threshold 300 vibe-ace-cut.opus -- has --threshold 0 --format text hungarian-dance-24.wav -- sort has --threads 2 vibe-ace.mp3 hungarian-dance.flac solo-trumpet.m4a -- \
	has not-audio.mp3 -- config=custom has hungarian-dance-24.wav
record has-empty has vibe-ace.mp3 -- has --format text vibe-ace.mp3

# --- stats -------------------------------------------------------------------
record stats store vibe-ace.mp3 hungarian-dance.flac drese-midi.ogg solo-trumpet.m4a -- stats -- stats --files -- stats --limit 2 -- \
	stats --db -- stats --verbose -- stats --format json -- stats --format csv -- stats --format json --verbose -- \
	stats --format csv --limit 1 -- stats --help -- config=verbose stats
record stats-custom-db config=custom store vibe-ace.ogg drese-midi.ogg hungarian-dance.flac -- config=custom stats --verbose

# --- cache -------------------------------------------------------------------
record cache cache drese-midi.ogg vibe-ace.mp3 -- cache drese-midi.ogg -- cache -f drese-midi.ogg -- store_cached -- stats -- \
	store_cached -- query vibe-ace-cut.opus
record cache-threads sort cache --threads 3 . -- sort store_cached -- stats
record cache-failures cache not-audio.mp3 empty.wav -- store_cached -- config=custom cache vibe-ace.ogg -- config=custom store_cached

# --- dedup -------------------------------------------------------------------
record dedup dedup . -- dedup --skip-store . -- dedup --format json --skip-store .
record dedup-fragmented store vibe-ace.ogg -- dedup --fragmented --skip-store . -- dedup --no-identity-match --skip-store vibe-ace.mp3 vibe-ace.ogg

# --- clear -------------------------------------------------------------------
record clear store drese-midi.ogg -- clear input=n -- stats -- clear input=y -- stats -- store drese-midi.ogg -- clear -f -- stats -- clear input=\\n
record clear-empty clear -f -- clear input=yes

# --- configured behaviour ------------------------------------------------------
record lite config=lite store vibe-ace.mp3 drese-midi.ogg -- config=lite query vibe-ace-cut.opus -- config=lite stats --verbose
record pair config=pair store vibe-ace.mp3 drese-midi.ogg -- config=pair query vibe-ace-cut.opus -- config=pair stats --db
record verbose config=verbose store vibe-ace.mp3 -- config=verbose query vibe-ace-cut.opus
record extensions config=custom store . -- config=custom stats --files -- config=custom dedup --skip-store .
record profile-mismatch store drese-midi.ogg -- config=lite store vibe-ace.mp3 -- config=lite query drese-midi.ogg -- stats
