#!/bin/sh
# Runs a sequence of olaf_c-style commands against one fresh, private index,
# so a single recorded case can cover store -> query -> delete flows.
#
#   sh rust/olaf_session.sh <olaf binary> <step> [-- <step>]...
#
# A step is the binary's own arguments. Two kinds of tokens are expanded:
#   @name[:start:duration]  raw 32-bit float, 16 kHz mono PCM decoded with
#                           ffmpeg from rust/fixtures/<name>.ogg
#   @empty / @odd           an empty file / a 6-byte file (one and a half samples)
# Step prefixes:
#   stdin=@name...          pipe that audio into the step's standard input
#   nohome                  run the step without HOME (index in ./db)
#   nodb                    remove the index folder before the step
#   tofile=<name>           write the step's standard output to <name> in the
#                           working folder instead (for store_cached)
# For every step the script prints "$ olaf <args>" and "[exit <code>]" on
# standard output. Standard output and error of the binary pass through.
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$here")
bin=$1; shift
case $bin in /*) ;; *) bin="$repo/$bin" ;; esac

work=$(mktemp -d "${TMPDIR:-/tmp}/olaf-session.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home/.olaf/db" "$work/cwd/db"

decode() { # name[:start:duration] -> path of raw audio
	spec=$1
	name=${spec%%:*}
	out="$work/$(printf '%s' "$spec" | tr ':/' '__').raw"
	if [ ! -f "$out" ]; then
		case $name in
		empty) : > "$out" ;;
		odd) printf 'abcdef' > "$out" ;;
		*)
			rest=${spec#"$name"}
			set -- -i "$repo/rust/fixtures/$name.ogg"
			if [ -n "$rest" ]; then
				start=$(echo "$rest" | cut -d: -f2)
				dur=$(echo "$rest" | cut -d: -f3)
				set -- "$@" -ss "$start" -t "$dur"
			fi
			ffmpeg -nostdin -loglevel error -y "$@" -ac 1 -ar 16000 -f f32le "$out" || exit 99
			;;
		esac
	fi
	printf '%s' "$out"
}

run_step() {
	stdin=/dev/null nohome=0 tofile=/dev/stdout
	while :; do
		case ${1:-} in
		stdin=@*) stdin=$(decode "${1#stdin=@}"); shift ;;
		nohome) nohome=1; shift ;;
		nodb) rm -rf "$work/home/.olaf/db"; shift ;;
		tofile=*) tofile="$work/cwd/${1#tofile=}"; shift ;;
		*) break ;;
		esac
	done
	shown=""
	n=0
	for a in "$@"; do
		shown="$shown $a"
		case $a in
		@*) a=$(decode "${a#@}") ;;
		esac
		n=$((n + 1))
		eval "arg_$n=\$a"
	done
	echo "\$ olaf$shown"
	set --
	i=1
	while [ $i -le $n ]; do eval "set -- \"\$@\" \"\$arg_$i\""; i=$((i + 1)); done
	if [ $nohome = 1 ]; then
		(cd "$work/cwd" && env -u HOME "$bin" "$@" < "$stdin" > "$tofile")
	else
		(cd "$work/cwd" && HOME="$work/home" "$bin" "$@" < "$stdin" > "$tofile")
	fi
	echo "[exit $?]"
}

step=""
for a in "$@"; do
	if [ "$a" = "--" ]; then
		eval "run_step $step"
		step=""
	else
		step="$step '$(printf '%s' "$a" | sed "s/'/'\\\\''/g")'"
	fi
done
[ -n "$step" ] && eval "run_step $step"
exit 0
