#!/bin/bash
# Check a portable olaf.com (rust/ape/build.sh) on Linux:
#   - the launcher, as upstream's targets/ape/smoke.sh checks it: parallel
#     first runs install one cached payload, later runs reuse it, a damaged
#     cache is repaired, a configuration beside olaf.com is found, and an
#     unknown command still exits 2;
#   - the cached payload is the archive's linux-<cpu> member;
#   - every case of rust/cli-cases replays through the launcher (help shows
#     the launcher's date, so a copy dated like the recordings is used).
#     Skipped: print (pending, as in tests/cases.rs) and no-home (the
#     launcher needs HOME to cache its payload, upstream's included);
#   - with upstream's olaf.com as a second argument, both carry the same
#     payload names in the same order.
#
#   rust/bench/ape_check.sh <olaf.com> [<upstream olaf.com>]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/.." && pwd)
ape=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

echo "== launcher"
export HOME="$work/test home"
mkdir -p "$HOME"
cp "$ape" "$work/olaf cli.com"
cli() { "$work/olaf cli.com" "$@"; }
echo '{"fragment_duration_in_seconds":47}' > "$work/olaf_config.json"
pids=()
for i in 1 2 3 4; do
	cli config > "$work/config.$i" &
	pids+=("$!")
done
for pid in "${pids[@]}"; do wait "$pid"; done
for file in "$work"/config.*; do grep -q 'fragment_duration_in_seconds: 47' "$file"; done
files=("$HOME"/.olaf-ape/*)
[[ ${#files[@]} == 1 && -x ${files[0]} ]]
echo "cached payload: ${files[0]##*/}"
ln "${files[0]}" "$work/first"
cli help > /dev/null
[[ ${files[0]} -ef "$work/first" ]]
printf broken > "${files[0]}"
cli help > /dev/null
cmp -s "${files[0]}" "$work/first" && exit 1
if cli unknown-command > /dev/null 2>&1; then exit 1; else [[ $? == 2 ]]; fi
cpu=$(uname -m | sed 's/arm64/aarch64/')
unzip -p "$ape" "payload/linux-$cpu" | cmp - "${files[0]}"
echo "ok"

echo "== recorded CLI cases through the launcher"
mkdir "$work/replay"
cp "$ape" "$work/replay/olaf.com"
touch -d 2026-01-02T12:00:00Z "$work/replay/olaf.com"
python3 - "$rust" "$work/replay/olaf.com" <<'PY'
import glob, os, re, subprocess, sys
rust, binary = sys.argv[1], sys.argv[2]
skip = {"print", "no-home"}
def args(toml):
    line = [l for l in toml.splitlines() if l.startswith("args = [")][0]
    return [a.replace('\\"', '"').replace('\\\\', '\\')
            for a in re.findall(r'"((?:[^"\\]|\\.)*)"', line[8:])]
def matches(expected, got):
    a, b = expected.splitlines(), got.splitlines()
    return len(a) == len(b) and all(
        re.fullmatch(".*".join(re.escape(p) for p in x.split("[..]")), y, re.S)
        for x, y in zip(a, b))
failed = 0
names = sorted(os.path.basename(p)[:-5] for p in glob.glob(f"{rust}/cli-cases/*.toml"))
for name in names:
    if name in skip:
        continue
    base = f"{rust}/cli-cases/{name}"
    run = subprocess.run(["sh", f"{rust}/cli/cli_session.sh", binary] + args(open(base + ".toml").read()),
                         capture_output=True, text=True)
    if not (matches(open(base + ".stdout").read(), run.stdout)
            and matches(open(base + ".stderr").read(), run.stderr)):
        failed += 1
        print(f"differs: {name}\n--- stdout\n{run.stdout}--- stderr\n{run.stderr}")
print(f"{len(names) - len(skip) - failed} of {len(names) - len(skip)} cases match")
sys.exit(1 if failed else 0)
PY

if [[ $# -ge 2 ]]; then
	echo "== payloads"
	list() { unzip -Z1 "$1" | grep '^payload/'; }
	diff <(list "$2") <(list "$ape")
	list "$ape"
fi
echo "olaf.com checks passed"
