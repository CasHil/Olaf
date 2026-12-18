#!/bin/bash
# Run the same session through two olaf.com files (the Rust one and
# upstream's) on this machine and compare what they print: help, config,
# store, stats, query, fragmented query, has, delete and an error, each with
# its own HOME. Times and speeds are masked. Used on every system olaf.com
# carries a native build for (CI job ape-run).
#
#   rust/bench/ape_compare.sh <olaf.com> <upstream olaf.com> <fixtures folder>
set -euo pipefail
abs() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
rust_ape=$(abs "$1")
upstream_ape=$(abs "$2")
fixtures=$(cd "$3" && pwd)
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

session() { # olaf.com label
	local ape=$1 label=$2 status
	mkdir -p "$work/$label/home" "$work/$label/bin"
	cp "$ape" "$work/$label/bin/olaf.com"
	touch -d 2026-01-02T12:00:00Z "$work/$label/bin/olaf.com" 2> /dev/null ||
		touch -t 202601021200 "$work/$label/bin/olaf.com"
	export HOME="$work/$label/home"
	cd "$fixtures"
	for cmd in "help" "config" "store drese-midi.ogg vibe-ace.ogg" "stats" \
		"query drese-midi.ogg" "query --fragmented hungarian-dance.ogg" \
		"has --format text vibe-ace.ogg solo-trumpet.ogg" "delete vibe-ace.ogg" \
		"stats" "store missing.ogg"; do
		echo "\$ olaf $cmd"
		status=0
		# shellcheck disable=SC2086
		"$work/$label/bin/olaf.com" $cmd > "$work/out" 2> "$work/err" || status=$?
		cat "$work/out" "$work/err"
		echo "[exit $status]"
	done | tr -d '\r' | sed -E \
		-e "s#$work/$label#/WORK#g" \
		-e "s#[^ ']*[\\/]$label[\\/]home#/WORK/home#g" \
		-e 's/ in [0-9.]+s \([0-9]+ times realtime\)/ in [..]/g' > "$work/$label.txt"
}
session "$rust_ape" rust
session "$upstream_ape" upstream
if diff -u "$work/upstream.txt" "$work/rust.txt"; then
	echo "same output as upstream's olaf.com ($(wc -l < "$work/rust.txt") lines)"
else
	exit 1
fi
