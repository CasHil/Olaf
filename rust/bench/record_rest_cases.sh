#!/bin/bash
# Record what upstream's REST server, load balancer, clients and web page
# (the Zig `olaf rest ...`) answer, for the replay test of the Rust CLI
# (rust/cli/tests/rest_cases.rs). Run it again only when the expected
# output should change, and review the diff.
#
#   rust/bench/record_rest_cases.sh <upstream olaf binary> [<case>...]
#
# Build the reference as for record_cli_cases.sh. Each case is a
# rest_session.py run (servers on ports 18920-18939), stored like
# rust/cli-cases: <name>.toml, <name>.stdout and <name>.stderr. Times and
# speeds are written as [..], which matches any text in a line. Naming
# cases records only those. The tls case needs `unshare -rm` (user
# namespaces) to put its test CA in place of the system CA bundle.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/.." && pwd)
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
cases="$rust/rest-cases"
shift
only=" $* "
[[ $# -gt 0 ]] || find "$cases" -maxdepth 1 -type f \( -name '*.toml' -o -name '*.stdout' -o -name '*.stderr' \) -delete

normalize() {
	sed -E \
		-e 's/ in [0-9]+ ms/ in [..] ms/g' \
		-e 's/ in [0-9.]+s \([0-9]+ times realtime\)/ in [..]/g' \
		-e 's/"(cpu_seconds|realtime_factor|search_time_seconds)": ?[0-9.e+-]+/"\1":[..]/g' \
		-e 's/^(store,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*,[^,]*),[0-9.]+,[0-9.]+,[0-9]+$/\1,[..]/'
}

record() { # name step-args...
	local name=$1 sep="" a
	shift
	[[ $only == "  " || $only == *" $name "* ]] || return 0
	{
		printf 'bin.name = "olaf"\nargs = ['
		for a in "$@"; do
			a=${a//\\/\\\\}
			a=${a//\"/\\\"}
			printf '%s"%s"' "$sep" "$a"
			sep=", "
		done
		printf ']\nfs.sandbox = true\n'
	} > "$cases/$name.toml"
	timeout 300 python3 "$rust/cli/rest_session.py" "$bin" "$@" \
		> "${cases:?}/${name:?}.stdout.raw" 2> "${cases:?}/${name:?}.stderr.raw" || true
	normalize < "$cases/$name.stdout.raw" > "$cases/$name.stdout"
	normalize < "$cases/$name.stderr.raw" > "$cases/$name.stderr"
	rm -f "${cases:?}/${name:?}.stdout.raw" "${cases:?}/${name:?}.stderr.raw"
}

S=18920
U=http://127.0.0.1:$S
L=http://127.0.0.1:18930

# --- one server: the API ------------------------------------------------------
record api config=base serve=$S rest serve --listen $S -- \
	req=$S GET /api/healthz -- req=$S GET /api/healtz/ -- req=$S HEAD /api/stats -- \
	req=$S POST "/api/store?identifier=drese" drese-midi.ogg -- \
	req=$S POST "/api/store?identifier=vibe%20ace&force=false" vibe-ace.mp3 -- \
	req=$S POST "/api/store?identifier=vibe+ace" vibe-ace.mp3 -- \
	req=$S POST "/api/store?identifier=vibe%20ace&force" vibe-ace.mp3 -- \
	req=$S POST "/api/store?identifier=%C3%A9t%C3%A9%2" hungarian-dance.flac -- \
	req=$S GET /api/stats -- \
	req=$S POST /api/query vibe-ace-cut.opus -- \
	req=$S POST "/api/query?identifier=vibe%20ace&no_identity_match=true" vibe-ace.mp3 -- \
	req=$S POST "/api/query?identifier=vibe%20ace&fragmented=1" vibe-ace.mp3 -- \
	req=$S POST "/api/query?fragmented" solo-trumpet.m4a -- \
	req=$S POST "/api/query?identifier=n" not-audio.mp3 -- \
	req=$S POST "/api/query" hungarian-dance-24.wav

record api-rejections config=base serve=$S rest serve --listen $S -- \
	req=$S GET /api/nope -- req=$S GET / -- req=$S POST /api/stats - -- req=$S GET /api/store -- req=$S PUT /api/query - -- \
	req=$S POST "/api/store?x=1" - -- req=$S POST /api/store - -- req=$S POST "/api/store?identifier=" - -- \
	req=$S POST "/api/store?identifier=e&force=maybe" - -- req=$S POST "/api/query?force" - -- \
	req=$S GET "/api/stats?identifier=x" -- req=$S POST "/api/store?identifier=e" - -- req=$S POST /api/query - -- \
	raw=$S 'POST /api/query HTTP/1.1\r\ncontent-length: 9999999999\r\n\r\n' -- \
	raw=$S 'POST /api/query HTTP/1.1\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n4\r\nabcd\r\n0\r\n\r\n' -- \
	raw=$S 'POST /api/nope HTTP/1.1\r\nexpect: 100-continue\r\ncontent-length: 5\r\n\r\n' -- \
	raw=$S 'POST /api/query HTTP/1.1\r\nexpect: 100-continue\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello' -- \
	raw=$S 'GET /api/nope HTTP/1.1\r\n\r\nGET /api/healthz HTTP/1.0\r\n\r\n' -- \
	raw=$S 'POST /api/nope HTTP/1.1\r\ncontent-length: 3\r\n\r\nabcGET /api/healthz HTTP/1.1\r\nconnection: close\r\n\r\n' -- \
	raw=$S 'GET /api/healthz HTTP/1.1\r\ncontent-length: 1\r\ncontent-length: 1\r\n\r\n' -- \
	raw=$S 'BREW /api/healthz HTTP/1.1\r\n\r\n' -- raw=$S 'GET /api/healthz HTTP/2\r\n\r\n' -- raw=$S 'hello\r\n\r\n'

record serve-n config=base serve=18922 sorted rest serve --listen $S -n 3 -- \
	req=$S GET /api/healthz -- req=18921 POST "/api/store?identifier=a" drese-midi.ogg -- req=18922 GET /api/stats -- \
	req=$S GET /api/stats -- stop -- \
	config=shared serve=$S rest serve --listen $S -- req=$S GET /api/stats

record serve-errors config=base serve=$S rest serve --listen $S -- \
	rest serve --listen $S -- rest serve --listen 65535 -n 2 -- \
	config=shared rest serve -n 2 -- config=badlisten rest serve -- config=badlisten rest store drese-midi.ogg -- \
	config=badstrategy rest serve-lb -- config=nobackends rest serve-lb -- \
	config=badbackend rest serve-lb -- config=base rest serve --listen 192.0.2.1:18921 -- rest -- rest serve extra.ogg

# --- clients ------------------------------------------------------------------
record clients config=base serve=$S rest serve --listen $S -- \
	rest store $U drese-midi.ogg vibe-ace.mp3 -- rest store $U/ drese-midi.ogg -- \
	rest store -f --format csv $U drese-midi.ogg -- rest store --format json $U solo-trumpet.m4a -- \
	rest store --with-ids $U hungarian-dance.flac hd -- \
	rest query $U vibe-ace-cut.opus -- rest query --format json $U vibe-ace-cut.opus -- \
	rest query --fragmented $U vibe-ace.mp3 -- rest query --format json --fragmented $U vibe-ace.mp3 -- \
	rest query --no-identity-match $U vibe-ace.mp3 -- rest query $U vibe-ace.mp3 -- \
	rest query --with-ids $U hungarian-dance-24.wav x -- rest query --format human $U vibe-ace.mp3 -- \
	rest has $U vibe-ace-cut.opus drese-midi.wav -- rest has --format text $U vibe-ace-cut.opus hungarian-dance-24.wav -- \
	rest has --threshold 500 $U vibe-ace-cut.opus -- \
	rest query $U not-audio.mp3 missing.ogg -- rest store $U empty.wav -- \
	rest query http://127.0.0.1:18929 vibe-ace-cut.opus -- rest query ftp://x vibe-ace-cut.opus -- \
	rest query $U/sub vibe-ace-cut.opus -- \
	config=listen rest query vibe-ace-cut.opus

# --- load balancer --------------------------------------------------------------
record lb config=lb serve=18922 sorted rest serve --listen 18921 -n 2 -- serve=18930 rest serve-lb --listen 18930 -- \
	req=18930 GET /api/healthz -- \
	req=18930 POST "/api/store?identifier=drese" drese-midi.ogg -- \
	req=18930 POST "/api/store?identifier=vibe" vibe-ace.mp3 -- \
	req=18930 POST "/api/store?identifier=vibe2" vibe-ace.mp3 -- \
	req=18930 POST "/api/store?identifier=vibe2" vibe-ace.mp3 -- \
	req=18930 GET /api/stats -- req=18930 POST "/api/query?fragmented" vibe-ace.mp3 -- \
	req=18930 POST "/api/query?identifier=n" not-audio.mp3 -- req=18930 POST "/api/store?x" - -- \
	rest query $L vibe-ace-cut.opus -- rest has --format text $L vibe-ace-cut.opus -- \
	rest store --format json $L hungarian-dance.flac solo-trumpet.m4a

record lb-mismatch config=base serve=$S rest serve --listen $S -- config=lite serve=18921 rest serve --listen 18921 -- \
	config=mixed serve=18930 rest serve-lb --listen 18930 -- \
	req=18930 GET /api/healthz -- req=18930 POST "/api/store?identifier=x" drese-midi.ogg -- req=18930 GET /api/stats

record lb-nested config=lb serve=18922 sorted rest serve --listen 18921 -n 2 -- serve=18930 rest serve-lb --listen 18930 -- \
	config=nested serve=18931 rest serve-lb --listen 18931 -- \
	req=18931 POST "/api/store?identifier=drese" drese-midi.ogg -- req=18931 POST /api/query drese-midi.ogg -- req=18931 GET /api/healthz

record lb-down config=down serve=18930 rest serve-lb --listen 18930 -- \
	req=18930 GET /api/healthz -- req=18930 POST "/api/store?identifier=x" drese-midi.ogg -- req=18930 GET /api/stats -- \
	rest store $L drese-midi.ogg

# --- https: a TLS proxy in front of a server; trust=ca installs the test CA --------
T=https://127.0.0.1:18925
record tls config=base serve=$S rest serve --listen $S -- \
	tls=18925 $S server -- tls=18926 $S server -- tls=18927 $S untrusted -- tls=18928 $S wronghost -- \
	rest query $T vibe-ace-cut.opus -- \
	trust=ca rest store $T drese-midi.ogg vibe-ace.mp3 -- rest query $T/ vibe-ace-cut.opus -- \
	rest query --format json https://localhost:18926 vibe-ace-cut.opus -- rest has --format text $T vibe-ace-cut.opus -- \
	rest query https://127.0.0.1:18927 vibe-ace-cut.opus -- rest query https://127.0.0.1:18928 vibe-ace-cut.opus -- \
	rest query https://127.0.0.1:18929 vibe-ace-cut.opus -- \
	config=tls serve=18930 rest serve-lb --listen 18930 -- req=18930 GET /api/healthz -- \
	req=18930 POST "/api/store?identifier=solo" solo-trumpet.m4a -- req=18930 POST /api/query vibe-ace-cut.opus -- \
	req=18930 GET /api/stats

# --- web page -------------------------------------------------------------------
record robust config=robust serve=$S rest serve --listen $S -- \
	req=$S POST "/api/store?identifier=vibe" vibe-ace.mp3 -- req=$S POST "/api/store?identifier=drese" drese-midi.ogg -- \
	req=$S GET /api/stats -- req=$S POST /api/query vibe-ace-cut.opus -- \
	req=$S POST "/api/query?identifier=vibe&no_identity_match=true" vibe-ace.mp3 -- \
	req=$S POST "/api/query?fragmented" drese-midi.wav -- \
	rest query $U vibe-ace-cut.opus -- rest query --format json $U vibe-ace-cut.opus -- rest store --format json $U hungarian-dance.flac

record ui config=ui store vibe-ace.mp3 drese-midi.ogg -- store --with-ids hungarian-dance.flac hd -- \
	to_raw vibe-ace-cut.opus hungarian-dance.flac -- serve=$S rest serve --listen $S -- \
	req=$S GET /ui -- req=$S HEAD /ui/ -- req=$S PUT /ui - -- req=$S GET "/ui?x=1" -- \
	form=$S /ui vibe-ace-cut.opus -- form=$S /ui hungarian-dance-24.wav -- form=$S /ui vibe-ace-cut.opus other -- \
	form=$S /ui empty.wav -- req=$S POST /ui - -- form=$S /ui not-audio.mp3 -- \
	raw=$S 'POST /ui HTTP/1.1\r\ncontent-type: multipart/form-data; boundary=b\r\ncontent-length: 9\r\nconnection: close\r\n\r\nno parts!' -- \
	req=$S GET /ui_live -- wav=$S /ui_live olaf_audio_vibe-ace-cut.raw 6 "x-olaf-session: s1" "x-olaf-request: r9" -- \
	wav=$S /ui_live olaf_audio_vibe-ace-cut.raw 3 -- wav=$S /ui_live olaf_audio_hungarian-dance.raw 15 -- \
	wav=$S /ui_live olaf_audio_vibe-ace-cut.raw 0.001 -- req=$S POST /ui_live - -- req=$S DELETE /ui_live -- \
	req=$S GET /api/healthz

echo "recorded $(find "$cases" -maxdepth 1 -name '*.toml' | wc -l) cases in $cases"
