#!/bin/sh
# Runs a sequence of `olaf` (desktop CLI) commands in a fresh, private
# sandbox, so one recorded case can cover store -> query -> delete flows.
# Used to record cases from upstream's Zig build and to replay them against
# the Rust port (rust/cli/tests/cases.rs).
#
#   sh rust/cli/cli_session.sh <olaf binary> <step> [-- <step>]...
#
# The working folder, /tmp/olaf-cli-session, holds the clips of
# rust/fixtures and rust/fixtures/cli; ../clips holds rust/fixtures/cli-short. HOME, TMPDIR and the executable's
# date in `olaf help` are private and fixed. Step prefixes:
#   config=<name>     use rust/cli-cases/configs/<name>.json as
#                     ~/.olaf/olaf_config.json from this step on
#   stdin=<file>      feed <file> (in the working folder) to standard input
#   input=<text>      feed <text> (\n for newlines) to standard input
#   sort              sort the step's output lines (multi-threaded runs)
#   nohome            run the step without HOME
# Each step prints "$ olaf <args>" and "[exit <code>]" on standard output.
# Paths into the sandbox are printed as /WORK.
set -u
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
bin=$1; shift
case $bin in /*) ;; *) bin="$PWD/$bin" ;; esac

# A fixed path: recordings are identified by a hash of their full path, so
# the identifiers in the recorded output depend on it. One session at a time.
work=/tmp/olaf-cli-session
rm -rf "$work"
mkdir -p "$work"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home" "$work/tmp" "$work/cwd"
cp "$rust"/fixtures/*.ogg "$rust"/fixtures/cli/* "$work/cwd/"
# Clips outside the working folder, so folder commands do not see them.
mkdir -p "$work/clips"
cp "$rust"/fixtures/cli-short/* "$work/clips/"
: > "$work/launcher"
touch -d 2026-01-02T12:00:00Z "$work/launcher"

run_step() {
	stdin=/dev/null nohome=0 sort=0
	while :; do
		case ${1:-} in
		config=*) mkdir -p "$work/home/.olaf"; cp "$rust/cli-cases/configs/${1#config=}.json" "$work/home/.olaf/olaf_config.json"; shift ;;
		stdin=*) stdin="$work/cwd/${1#stdin=}"; shift ;;
		input=*) printf '%b' "${1#input=}" > "$work/input"; stdin="$work/input"; shift ;;
		sort) sort=1; shift ;;
		nohome) nohome=1; shift ;;
		*) break ;;
		esac
	done
	printf '$ olaf %s\n' "$*"
	if [ $nohome = 1 ]; then
		(cd "$work/cwd" && env -i PATH="$PATH" TMPDIR="$work/tmp" OLAF_APE_PATH="$work/launcher" "$bin" "$@" < "$stdin" > "$work/out" 2> "$work/err")
	else
		(cd "$work/cwd" && env -i PATH="$PATH" HOME="$work/home" TMPDIR="$work/tmp" OLAF_APE_PATH="$work/launcher" "$bin" "$@" < "$stdin" > "$work/out" 2> "$work/err")
	fi
	code=$?
	for f in out err; do
		sed "s|$work|/WORK|g" "$work/$f" > "$work/$f.n"
		if [ $sort = 1 ]; then LC_ALL=C sort "$work/$f.n" -o "$work/$f.n"; fi
	done
	cat "$work/out.n"
	cat "$work/err.n" >&2
	printf '[exit %s]\n' "$code"
}

step=
for arg in "$@"; do
	if [ "$arg" = "--" ]; then
		# shellcheck disable=SC2086
		eval "run_step $step"
		step=
	else
		step="$step '$(printf '%s' "$arg" | sed "s/'/'\\\\''/g")'"
	fi
done
eval "run_step $step"
