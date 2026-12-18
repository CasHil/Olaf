#!/bin/bash
# Builds upstream's C inspector module (src/olaf_wasm_inspector.c) the way
# `zig build web-inspector` does, without the build's package dependencies:
# same sources and defines, -Os, a WASI reactor that also exports malloc and
# free.
#
#   rust/wasm-inspector/build_c_wasm.sh OUT.wasm
#
# Needs zig 0.17 on PATH (or ZIG=...); `pip install ziglang==0.17.1` and
# ZIG="python3 -m ziglang" works too.
set -euo pipefail
out=$(realpath -m "${1:?usage: build_c_wasm.sh OUT.wasm}")
root=$(cd "$(dirname "$0")/../.." && pwd)
zig=${ZIG:-zig}
cd "$root"
g=src/vendored/gbr/src
$zig cc -w -target wasm32-wasi -mexec-model=reactor -Os -s \
  -std=gnu11 -DOLAF_GABOR -DOLAF_INSPECTOR \
  -Isrc -Isrc/vendored/pffft -Isrc/vendored/c-algorithms -I$g \
  -Wl,--export=malloc -Wl,--export=free \
  $g/*.c \
  src/olaf_wasm_inspector.c \
  src/olaf_log_peaks.c \
  src/olaf_spectral_frontend.c \
  src/olaf_geometry.c \
  src/vendored/pffft/pffft.c \
  src/vendored/c-algorithms/hash-table.c \
  src/olaf_max_filter_perceptual_van_herk.c \
  src/olaf_features.c \
  src/olaf_ep_extractor.c \
  src/olaf_fp_extractor.c \
  src/olaf_fp_matcher.c \
  src/olaf_config.c \
  -o "$out"
