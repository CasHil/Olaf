#!/bin/bash
# Compare the Rust PFFFT setups with C's pffft.c, bit for bit, for every size
# and kind gbr uses (real 32..65536, complex 16..65536, forward and backward):
#   1. the SIMD path on the host (C with SSE),
#   2. the scalar path on the host (C with -DPFFFT_SIMD_DISABLE),
#   3. the scalar path on wasm32, if zig and node are installed (C built by
#      zig for wasm32-wasi, which has no simd128 and so takes the scalar path).
#
#   rust/bench/gabor/pffft_check.sh
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
crate="$root/rust/olaf"
pffft="$root/src/vendored/pffft"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

gcc -O2 -I"$pffft" "$here/pffft_dump.c" "$pffft/pffft.c" -lm -o "$work/simd"
gcc -O2 -DPFFFT_SIMD_DISABLE -I"$pffft" "$here/pffft_dump.c" "$pffft/pffft.c" -lm -o "$work/scalar" 2>/dev/null
(cd "$crate" && cargo build -q --release --example pffft_dump) || exit 1
rust="$crate/target/release/examples/pffft_dump"
cmp -s <("$work/simd") <("$rust") && echo "SIMD path: identical" || { echo "SIMD path: DIFFERENT"; fail=1; }
cmp -s <("$work/scalar") <("$rust" scalar) && echo "scalar path: identical" || { echo "scalar path: DIFFERENT"; fail=1; }

if command -v zig >/dev/null && command -v node >/dev/null; then
	cat >"$work/run.mjs" <<'JS'
import { WASI } from "node:wasi"; import fs from "node:fs";
const [file, ...args] = process.argv.slice(2);
const wasi = new WASI({ version: "preview1", args: ["x", ...args] });
const m = await WebAssembly.compile(fs.readFileSync(file));
wasi.start(await WebAssembly.instantiate(m, wasi.getImportObject()));
JS
	zig cc -target wasm32-wasi -Os -I"$pffft" "$here/pffft_dump.c" "$pffft/pffft.c" -o "$work/c.wasm" 2>/dev/null
	(cd "$crate" && cargo build -q --release --example pffft_dump --target wasm32-wasip1 --no-default-features) || exit 1
	cmp -s <(node --no-warnings "$work/run.mjs" "$work/c.wasm") \
		<(node --no-warnings "$work/run.mjs" "$crate/target/wasm32-wasip1/release/examples/pffft_dump.wasm" scalar) \
		&& echo "wasm32 scalar path: identical" || { echo "wasm32 scalar path: DIFFERENT"; fail=1; }
else
	echo "wasm32: skipped (needs zig and node)"
fi
exit $fail
