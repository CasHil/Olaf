#!/bin/bash
# Run upstream's Python wrapper against the C libolaf.so (`make lib`) and the
# Rust one (rust/olaf-ffi), and compare everything byte for byte: stdout,
# stderr, exit status and every record of the indexes written.
#
#   rust/bench/python_check.sh
#
# The CFFI extension is built once, against the C headers, by `uv sync` in
# targets/python-wrapper; only bin/libolaf.so changes between the two runs.
# The cases are in python_cases.py. With KEEP=DIR the outputs of both runs
# are kept in DIR/c and DIR/rs.
#
# Needs gcc, make, cargo, uv and the corpus (rust/bench/fetch_corpus.sh).
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
wrapper="$root/targets/python-wrapper"
work=$(mktemp -d)
saved=""
restore() {
	[ -n "$saved" ] && cp "$saved" "$root/bin/libolaf.so"
	rm -rf "$work"
}
trap restore EXIT

[ -f "$root/bin/libolaf.so" ] && { saved="$work/saved-libolaf.so"; cp "$root/bin/libolaf.so" "$saved"; }

(cd "$root" && make lib >"$work/make.log" 2>&1) || { cat "$work/make.log"; exit 1; }
rm -f "$root"/*.o
cp "$root/bin/libolaf.so" "$work/libolaf-c.so"
(cd "$here/../olaf-ffi" && cargo build --release --locked) || exit 1
lmdb="$root/src/vendored/lmdb"
gcc -O1 -w -pthread -I"$lmdb" -o "$work/lmdb_dump" "$here/lmdb_dump.c" "$lmdb/mdb.c" "$lmdb/midl.c" || exit 1
cp "$here/../olaf-ffi/target/release/libolaf.so" "$work/libolaf-rs.so"
(cd "$wrapper" && uv sync --locked --reinstall-package python-wrapper >"$work/uv.log" 2>&1) || { cat "$work/uv.log"; exit 1; }

run() { # c|rs
	cp "$work/libolaf-$1.so" "$root/bin/libolaf.so"
	rm -rf "$work/home" "$work/cases"
	mkdir -p "$work/home" "$work/cases" "$work/$1"
	(cd "$wrapper" && HOME="$work/home" uv run --locked --no-sync python "$here/python_cases.py" \
		"$here/corpus/raw" "$work/cases" >"$work/$1/stdout" 2>"$work/$1/stderr")
	echo $? >"$work/$1/status"
	# Every index, record by record.
	[ -n "${KEEP:-}" ] && { mkdir -p "$KEEP/$1"; cp "$work/$1"/* "$KEEP/$1/" 2>/dev/null; }
	(cd "$work" && find home cases -name data.mdb | sort | while read -r f; do
		echo "== $f"
		"$work/lmdb_dump" "$(dirname "$f")"
	done) >"$work/$1/indexes"
}
run c
run rs

fail=0
for f in status stdout stderr indexes; do
	if ! cmp -s "$work/c/$f" "$work/rs/$f"; then
		echo "DIFFERENT: $f"
		diff "$work/c/$f" "$work/rs/$f" | head -40
		fail=1
	fi
done
lines=$(wc -l <"$work/c/stdout")
echo "stdout $lines lines, stderr $(wc -l <"$work/c/stderr") lines, exit status $(cat "$work/c/status"), $(grep -c '^==' "$work/c/indexes") indexes with $(grep -vc '^[=[]' "$work/c/indexes") records"
[ "$(cat "$work/c/status")" = 214 ] || { echo "the cases did not run to their end"; tail -5 "$work/c/stderr"; fail=1; }
if [ $fail = 0 ]; then
	echo "Python wrapper: C and Rust libraries identical"
fi
exit $fail
