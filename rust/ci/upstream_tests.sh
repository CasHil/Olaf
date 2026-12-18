#!/bin/bash
# Runs upstream's own Zig test suite (`zig build test`) with its functional
# tests pointed at the Rust CLI instead of the Zig one. Those tests drive
# the `olaf` binary end to end (store, query, has, stats, cache, dedup,
# rest serve and serve-lb, the web UI, paths, threads, errors) over the
# Panako test dataset, which they download into dataset/ on first use.
#
#   rust/ci/upstream_tests.sh <rust olaf binary> [dataset folder]
#
# Works on a scratch copy of the committed tree, so upstream's files stay
# untouched; the only change is where build.zig points the tests' `cli`
# option. Needs zig 0.17.1 and the FFmpeg submodule.
set -euo pipefail
root=$(git rev-parse --show-toplevel)
bin=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$root" archive HEAD | tar -x -C "$work"
cp -r "$root/targets/cli/vendored/ffmpeg/upstream/." "$work/targets/cli/vendored/ffmpeg/upstream/"
if [ -n "${2:-}" ]; then
	mkdir -p "$2"
	ln -s "$(realpath "$2")" "$work/dataset"
fi
python3 - "$work/build.zig" "$bin" <<'PY'
import sys
path = sys.argv[1]
s = open(path).read()
old = 'test_options.addOptionPathUntracked("cli", .{ .relative = .{ .base = .install_bin, .sub_path = "olaf" } });'
assert s.count(old) == 1, "build.zig changed: update rust/ci/upstream_tests.sh"
new = 'test_options.addOptionPathUntracked("cli", .{ .cwd_relative = "%s" });' % sys.argv[2]
open(path, "w").write(s.replace(old, new))
PY
cd "$work"
zig build test -Doptimize=ReleaseFast -Dcpu=baseline --summary failures
