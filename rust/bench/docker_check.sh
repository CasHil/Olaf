#!/bin/bash
# Compare an olaf container image with upstream's (targets/docker): the
# image settings, every path with its mode and owner, and what a series of
# containers sharing one data volume print (help, config, store, stats,
# query from a mount and from stdin, has, delete, errors, the REST server
# on a published port, and that the image has no shell).
#
#   rust/bench/docker_check.sh <image> [<platform>]           compare
#   rust/bench/docker_check.sh --record <image> [<platform>]  record
#
# The recording (rust/docker-cases/session.txt) comes from upstream's image:
# targets/docker/Dockerfile built with -Dcpu=baseline -Doptimize=small.
# Dates, times, speeds and pointers are masked.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/.." && pwd)
record=0
if [[ ${1:-} == --record ]]; then
	record=1
	shift
fi
image=$1
platform=${2:-linux/$(uname -m | sed 's/x86_64/amd64/; s/aarch64/arm64/')}
expected="$rust/docker-cases/session.txt"

work=$(mktemp -d)
volume=$(docker volume create)
server=""
cleanup() {
	if [[ -n $server ]]; then docker rm -f "$server" >/dev/null 2>&1 || true; fi
	docker volume rm "$volume" >/dev/null
	rm -rf "${work:?}"
}
trap cleanup EXIT
mkdir "$work/music"
cp "$rust"/fixtures/*.ogg "$rust"/fixtures/cli/vibe-ace.mp3 "$rust"/fixtures/cli/drese-midi.wav \
	"$rust"/fixtures/cli/not-audio.mp3 "$work/music/"
chmod -R a+rX "$work/music"
run=(docker run --rm --platform "$platform" -v "$volume:/data" -v "$work/music:/music:ro")

normalize() {
	sed -E \
		-e 's/^(Olaf) [0-9]{4}\.[0-9]{2}\.[0-9]{2} /\1 [date] /' \
		-e 's/0x[0-9a-f]{4,}/0x[..]/g' \
		-e 's/ in [0-9]+ ms/ in [..] ms/g' \
		-e 's/"(search_time_seconds|realtime_factor)": [0-9.e+-]+/"\1": [..]/' \
		-e 's/ in [0-9.]+s \([0-9]+ times realtime\)/ in [..]/g' \
		-e 's/^(store,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*),[0-9.]+,[0-9.]+,[0-9]+$/\1,[..]/'
}

step() { # title command...
	local status=0
	echo "\$ $1"
	shift
	"$@" > "$work/out" 2> "$work/err" || status=$?
	normalize < "$work/out"
	sed 's/^/[stderr] /' "$work/err" | normalize
	echo "[exit $status]"
}

{
	echo "## image"
	docker image inspect "$image" --format \
		'user={{.Config.User}} workdir={{.Config.WorkingDir}} entrypoint={{json .Config.Entrypoint}} cmd={{json .Config.Cmd}} volumes={{json .Config.Volumes}} ports={{json .Config.ExposedPorts}}'
	docker image inspect "$image" --format '{{range .Config.Env}}{{println .}}{{end}}' | sort | sed '/^$/d'
	echo "## files"
	container=$(docker create --platform "$platform" "$image")
	# Without what the container runtime adds (/.dockerenv, /dev, /proc,
	# /sys, hostname, hosts, resolv.conf).
	docker export "$container" | tar -tvf - | awk '{print $1, $2, $NF}' | sort -k3 |
		grep -Ev ' (\.dockerenv|/proc/mounts|(dev|proc|sys)/.*|etc/(hostname|hosts|resolv\.conf))$' || true
	docker rm "$container" >/dev/null
	echo "## runs"
	step "olaf help" "${run[@]}" "$image"
	step "olaf config" "${run[@]}" "$image" config
	step "olaf store drese-midi.ogg" "${run[@]}" "$image" store /music/drese-midi.ogg
	step "olaf store vibe-ace.mp3 hungarian-dance.ogg" "${run[@]}" "$image" store vibe-ace.mp3 hungarian-dance.ogg
	step "olaf stats" "${run[@]}" "$image" stats
	step "olaf query drese-midi.wav" "${run[@]}" "$image" query drese-midi.wav
	step "olaf query - < vibe-ace.ogg" "${run[@]}" -i "$image" query - < "$work/music/vibe-ace.ogg"
	step "olaf has solo-trumpet.ogg vibe-ace.mp3" "${run[@]}" "$image" has solo-trumpet.ogg vibe-ace.mp3
	step "olaf store not-audio.mp3" "${run[@]}" "$image" store not-audio.mp3
	step "olaf delete vibe-ace.mp3" "${run[@]}" "$image" delete vibe-ace.mp3
	step "olaf stats" "${run[@]}" "$image" stats
	echo "\$ olaf (no shell)"
	if "${run[@]}" --entrypoint /bin/sh "$image" -c true > /dev/null 2>&1; then
		echo "[a shell ran]"
	else
		echo "[no shell]"
	fi
	echo "## rest"
	port=18950
	server=$(docker run -d --platform "$platform" -v "$volume:/data" -p "127.0.0.1:$port:8080" "$image" rest serve --listen 0.0.0.0:8080)
	for _ in $(seq 100); do
		curl -sf "http://127.0.0.1:$port/api/healthz" > /dev/null 2>&1 && break
		sleep 0.1
	done
	step "GET /api/healthz" curl -s "http://127.0.0.1:$port/api/healthz"
	step "POST /api/query" curl -s -X POST --data-binary "@$work/music/drese-midi.wav" "http://127.0.0.1:$port/api/query"
	docker stop -t 10 "$server" > /dev/null
	step "server log" docker logs "$server"
	docker rm "$server" > /dev/null
	server=""
} > "$work/session.txt"

if [[ $record == 1 ]]; then
	mkdir -p "$(dirname "$expected")"
	cp "$work/session.txt" "$expected"
	echo "recorded $expected"
elif diff -u "$expected" "$work/session.txt"; then
	echo "same as upstream's image"
else
	echo "differs from upstream's image" >&2
	exit 1
fi
