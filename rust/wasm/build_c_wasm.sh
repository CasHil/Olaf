#!/bin/bash
# Builds upstream's C browser module (src/olaf_wasm.c) the way `zig build web`
# does, without the build's package dependencies: same sources, -Os,
# a WASI reactor that also exports malloc and free.
#
#   rust/wasm/build_c_wasm.sh OUT.wasm [REFERENCE.h]
#
# With REFERENCE.h (a header `olaf_mem store` prints), that reference is
# compiled in instead of src/olaf_fp_ref_mem.h.
#
# Needs zig 0.17 on PATH (or ZIG=...); `pip install ziglang==0.17.1` and
# ZIG="python3 -m ziglang" works too.
set -euo pipefail
out=$(realpath -m "${1:?usage: build_c_wasm.sh OUT.wasm [REFERENCE.h]}")
root=$(cd "$(dirname "$0")/../.." && pwd)
zig=${ZIG:-zig}
cd "$root"
if [ -n "${2:-}" ]; then
  # olaf_db_mem.c includes the header from its own directory: use a copy.
  copy=$(mktemp -d)
  trap 'rm -rf "$copy"' EXIT
  cp -r src "$copy/src"
  cp "$2" "$copy/src/olaf_fp_ref_mem.h"
  cd "$copy"
fi
$zig cc -w -target wasm32-wasi -mexec-model=reactor -Os -s \
  -std=gnu11 \
  -Isrc -Isrc/vendored/lmdb -Isrc/vendored/pffft -Isrc/vendored/c-algorithms \
  -Wl,--export=malloc -Wl,--export=free \
  src/olaf_wasm.c \
  src/vendored/pffft/pffft.c \
  src/vendored/c-algorithms/hash-table.c \
  src/olaf_max_filter_perceptual_van_herk.c \
  src/olaf_features.c \
  src/olaf_ep_extractor.c \
  src/olaf_fp_extractor.c \
  src/olaf_db_mem.c \
  src/olaf_db_id.c \
  src/olaf_fp_db_writer_mem.c \
  src/olaf_fp_matcher.c \
  src/olaf_config.c \
  -o "$out"
